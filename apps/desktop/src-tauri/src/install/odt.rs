use crate::contracts::InstallArchitecture;
use crate::downloads::http::{build_client, OriginPolicy};
use dom_query::Document;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
use thiserror::Error;
use url::Url;

const ODT_DOWNLOAD_PAGE_URL: &str =
    "https://www.microsoft.com/en-us/download/details.aspx?id=49117";
const MAX_ODT_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ODT_DOWNLOAD_PAGE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OdtError {
    #[error("app_selection_unavailable")]
    NoAvailableApps,
    #[error("app_selection_empty")]
    EmptySelection,
    #[error("app_selection_invalid")]
    InvalidSelection,
    #[error("app_selection_unsupported:{0}")]
    UnsupportedApp(String),
    #[error("app_selection_unsupported_edition:{0}")]
    UnsupportedEdition(String),
    #[error("odt_offline_source_unavailable")]
    OfflineSourceUnavailable,
    #[error("odt_unavailable:{0}")]
    Unavailable(String),
}

pub fn validate_selection(
    available_apps: &[String],
    selected_apps: &[String],
) -> Result<Vec<String>, OdtError> {
    if available_apps.is_empty() {
        return Err(OdtError::NoAvailableApps);
    }
    if selected_apps.is_empty() {
        return Err(OdtError::EmptySelection);
    }

    let mut selected = Vec::with_capacity(selected_apps.len());
    for selected_app in selected_apps {
        let Some(canonical) = available_apps
            .iter()
            .find(|app| app.trim().eq_ignore_ascii_case(selected_app.trim()))
        else {
            return Err(OdtError::InvalidSelection);
        };
        if selected
            .iter()
            .any(|app: &String| app.eq_ignore_ascii_case(canonical.trim()))
        {
            return Err(OdtError::InvalidSelection);
        }
        selected.push(canonical.trim().to_owned());
    }

    for app in available_apps {
        if !selected
            .iter()
            .any(|selected_app| selected_app.eq_ignore_ascii_case(app.trim()))
        {
            odt_exclude_id(app)?;
        }
    }

    Ok(available_apps
        .iter()
        .filter(|app| {
            selected
                .iter()
                .any(|selected_app| selected_app.eq_ignore_ascii_case(app.trim()))
        })
        .map(|app| app.trim().to_owned())
        .collect())
}

pub fn build_configuration(
    product_id: &str,
    catalog_channel: &str,
    locale: &str,
    architecture: InstallArchitecture,
    available_apps: &[String],
    selected_apps: &[String],
    source_path: Option<&Path>,
) -> Result<String, OdtError> {
    if product_id.is_empty() || !product_id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(OdtError::InvalidSelection);
    }
    if locale.is_empty()
        || !locale
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(OdtError::InvalidSelection);
    }

    let selected = validate_selection(available_apps, selected_apps)?;
    let selected = selected
        .iter()
        .map(|app| app.to_ascii_lowercase())
        .collect::<std::collections::BTreeSet<_>>();
    let edition = match architecture {
        InstallArchitecture::X64 => "64",
        InstallArchitecture::X86 => "32",
    };
    let channel = odt_channel(product_id, catalog_channel)?;
    let channel = channel
        .map(|channel| format!(r#" Channel="{}""#, escape_xml_attribute(&channel)))
        .unwrap_or_default();
    let source = source_path
        .map(|path| {
            let path = path.to_string_lossy();
            format!(
                r#" SourcePath="{}" AllowCdnFallback="False""#,
                escape_xml_attribute(&path)
            )
        })
        .unwrap_or_default();

    let mut xml = format!(
        "<Configuration>\n  <Add OfficeClientEdition=\"{edition}\"{channel}{source}>\n    <Product ID=\"{}\">\n      <Language ID=\"{}\" />\n",
        escape_xml_attribute(product_id),
        escape_xml_attribute(locale)
    );
    for app in available_apps {
        if !selected.contains(&app.trim().to_ascii_lowercase()) {
            xml.push_str(&format!(
                "      <ExcludeApp ID=\"{}\" />\n",
                odt_exclude_id(app)?
            ));
        }
    }
    xml.push_str(
        "    </Product>\n  </Add>\n  <Display Level=\"Full\" AcceptEULA=\"TRUE\" />\n</Configuration>\n",
    );
    Ok(xml)
}

fn odt_channel(product_id: &str, catalog_channel: &str) -> Result<Option<String>, OdtError> {
    match catalog_channel {
        "retail" => Ok(None),
        "volume" => {
            let bytes = product_id.as_bytes();
            let year = bytes
                .windows(4)
                .find(|window| {
                    window[0] == b'2'
                        && window[1] == b'0'
                        && window[2].is_ascii_digit()
                        && window[3].is_ascii_digit()
                })
                .ok_or_else(|| OdtError::UnsupportedEdition(product_id.to_owned()))?;
            Ok(Some(format!(
                "PerpetualVL{}",
                std::str::from_utf8(year)
                    .map_err(|_| OdtError::UnsupportedEdition(product_id.to_owned()))?
            )))
        }
        _ => Err(OdtError::UnsupportedEdition(product_id.to_owned())),
    }
}

pub fn ensure_setup(data_dir: &Path) -> Result<PathBuf, OdtError> {
    let cache_dir = data_dir.join("tools").join("odt");
    let setup_path = cache_dir.join("setup.exe");
    if setup_path.is_file() {
        let mut cached = File::open(&setup_path).map_err(unavailable)?;
        let mut signature = [0; 2];
        if cached.read_exact(&mut signature).is_ok() && signature == *b"MZ" {
            return Ok(setup_path);
        }
        fs::remove_file(&setup_path).map_err(unavailable)?;
    }

    fs::create_dir_all(&cache_dir).map_err(unavailable)?;
    let staging = tempfile::Builder::new()
        .prefix("odt-")
        .tempdir_in(&cache_dir)
        .map_err(unavailable)?;
    let package_path = staging.path().join("officedeploymenttool.exe");
    let client = build_client(&OriginPolicy::Production).map_err(OdtError::Unavailable)?;
    let download_url = resolve_odt_download_url(&client)?;
    let mut response = client
        .get(download_url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(unavailable)?;
    if response.url().host_str() != Some("download.microsoft.com") {
        return Err(OdtError::Unavailable(
            "ODT package resolved to an unapproved Microsoft host".to_owned(),
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_ODT_DOWNLOAD_BYTES)
    {
        return Err(OdtError::Unavailable(
            "downloaded ODT package exceeds the size limit".to_owned(),
        ));
    }

    let mut package = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&package_path)
        .map_err(unavailable)?;
    let mut signature = [0; 2];
    response.read_exact(&mut signature).map_err(unavailable)?;
    if signature != *b"MZ" {
        return Err(OdtError::Unavailable(
            "Microsoft download did not return a Windows executable".to_owned(),
        ));
    }
    package.write_all(&signature).map_err(unavailable)?;
    let downloaded = io::copy(
        &mut response.take(MAX_ODT_DOWNLOAD_BYTES - signature.len() as u64 + 1),
        &mut package,
    )
    .map_err(unavailable)?
        + signature.len() as u64;
    if downloaded == 0 || downloaded > MAX_ODT_DOWNLOAD_BYTES {
        return Err(OdtError::Unavailable(
            "downloaded ODT package has an invalid size".to_owned(),
        ));
    }
    package.sync_all().map_err(unavailable)?;
    drop(package);

    let extracted = staging.path().join("extracted");
    fs::create_dir(&extracted).map_err(unavailable)?;
    extract_odt_package(&package_path, &extracted)?;
    let extracted_setup = extracted.join("setup.exe");
    if !extracted_setup.is_file() {
        return Err(OdtError::Unavailable(
            "ODT package did not contain setup.exe".to_owned(),
        ));
    }

    let staged_setup = staging.path().join("setup.exe");
    fs::copy(&extracted_setup, &staged_setup).map_err(unavailable)?;
    if let Err(error) = fs::rename(&staged_setup, &setup_path) {
        if is_windows_executable(&setup_path) {
            return Ok(setup_path);
        }
        return Err(unavailable(error));
    }
    Ok(setup_path)
}

fn is_windows_executable(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut signature = [0; 2];
    file.read_exact(&mut signature).is_ok() && signature == *b"MZ"
}

fn resolve_odt_download_url(client: &reqwest::blocking::Client) -> Result<Url, OdtError> {
    let response = client
        .get(ODT_DOWNLOAD_PAGE_URL)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(unavailable)?;
    if response.url().host_str() != Some("www.microsoft.com") {
        return Err(OdtError::Unavailable(
            "ODT download page resolved to an unapproved Microsoft host".to_owned(),
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_ODT_DOWNLOAD_PAGE_BYTES)
    {
        return Err(OdtError::Unavailable(
            "Microsoft ODT download page exceeds the size limit".to_owned(),
        ));
    }
    let mut html = String::new();
    response
        .take(MAX_ODT_DOWNLOAD_PAGE_BYTES + 1)
        .read_to_string(&mut html)
        .map_err(unavailable)?;
    if html.len() as u64 > MAX_ODT_DOWNLOAD_PAGE_BYTES {
        return Err(OdtError::Unavailable(
            "Microsoft ODT download page exceeds the size limit".to_owned(),
        ));
    }

    parse_odt_download_url(&html)
}

fn parse_odt_download_url(html: &str) -> Result<Url, OdtError> {
    let document = Document::from(html);
    document
        .select("a[href]")
        .iter()
        .filter_map(|anchor| anchor.attr("href"))
        .find_map(|href| {
            let url = match Url::parse(&href) {
                Ok(url) => url,
                Err(_) => Url::parse(ODT_DOWNLOAD_PAGE_URL).ok()?.join(&href).ok()?,
            };
            let filename = url.path_segments()?.last()?;
            (OriginPolicy::Production.validate_url(url.as_str()).is_ok()
                && url.host_str() == Some("download.microsoft.com")
                && url.username().is_empty()
                && url.password().is_none()
                && url.port().is_none()
                && filename
                    .to_ascii_lowercase()
                    .starts_with("officedeploymenttool_")
                && filename.to_ascii_lowercase().ends_with(".exe"))
            .then_some(url)
        })
        .ok_or_else(|| {
            OdtError::Unavailable("Microsoft ODT download link was not found".to_owned())
        })
}

fn odt_exclude_id(app: &str) -> Result<&'static str, OdtError> {
    match app.trim().to_ascii_lowercase().as_str() {
        "access" => Ok("Access"),
        "excel" => Ok("Excel"),
        "groove" | "onedrive" => Ok("Groove"),
        "lync" | "skype" => Ok("Lync"),
        "onenote" => Ok("OneNote"),
        "outlook" => Ok("Outlook"),
        "outlookforwindows" => Ok("OutlookForWindows"),
        "powerpoint" => Ok("PowerPoint"),
        "publisher" => Ok("Publisher"),
        "teams" => Ok("Teams"),
        "word" => Ok("Word"),
        _ => Err(OdtError::UnsupportedApp(app.trim().to_owned())),
    }
}

fn escape_xml_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&apos;")
}

fn unavailable(error: impl std::fmt::Display) -> OdtError {
    OdtError::Unavailable(error.to_string())
}

#[cfg(windows)]
fn extract_odt_package(package: &Path, destination: &Path) -> Result<(), OdtError> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    let destination = format!("/extract:{}", destination.display());
    let status = Command::new(package)
        .arg(destination)
        .arg("/quiet")
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(unavailable)?;
    if !status.success() {
        return Err(OdtError::Unavailable(format!(
            "ODT extraction exited with status {status}"
        )));
    }
    Ok(())
}

#[cfg(not(windows))]
fn extract_odt_package(_package: &Path, _destination: &Path) -> Result<(), OdtError> {
    Err(OdtError::Unavailable(
        "ODT extraction is supported only on Windows".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::InstallArchitecture;
    use std::path::Path;

    #[test]
    fn configuration_excludes_only_unselected_apps() {
        let included = ["Word", "Excel", "PowerPoint", "OneDrive"].map(str::to_owned);
        let selected = ["Word", "OneDrive"].map(str::to_owned);

        let xml = build_configuration(
            "O365ProPlusRetail",
            "retail",
            "pt-pt",
            InstallArchitecture::X64,
            &included,
            &selected,
            None,
        )
        .unwrap();

        assert!(xml.contains(r#"<Product ID="O365ProPlusRetail">"#));
        assert!(xml.contains(r#"<Language ID="pt-pt" />"#));
        assert!(xml.contains(r#"<ExcludeApp ID="Excel" />"#));
        assert!(xml.contains(r#"<ExcludeApp ID="PowerPoint" />"#));
        assert!(!xml.contains(r#"<ExcludeApp ID="Word" />"#));
        assert!(!xml.contains(r#"<ExcludeApp ID="Groove" />"#));
    }

    #[test]
    fn offline_configuration_uses_the_mounted_image_as_a_strict_source() {
        let included = ["Word", "Excel"].map(str::to_owned);
        let selected = ["Word"].map(str::to_owned);

        let xml = build_configuration(
            "ProPlus2021Retail",
            "retail",
            "en-us",
            InstallArchitecture::X86,
            &included,
            &selected,
            Some(Path::new(r"E:\Mounted & Office")),
        )
        .unwrap();

        assert!(xml.contains(r#"SourcePath="E:\Mounted &amp; Office""#));
        assert!(xml.contains(r#"OfficeClientEdition="32""#));
        assert!(xml.contains(r#"AllowCdnFallback="False""#));
    }

    #[test]
    fn empty_or_unexcludable_selections_are_rejected() {
        let included = ["Word", "InfoPath"].map(str::to_owned);
        let empty = Vec::new();
        let word_only = ["Word"].map(str::to_owned);

        assert!(build_configuration(
            "ProPlus2019Retail",
            "retail",
            "en-us",
            InstallArchitecture::X64,
            &included,
            &empty,
            None,
        )
        .is_err());
        assert!(build_configuration(
            "ProPlus2019Retail",
            "retail",
            "en-us",
            InstallArchitecture::X64,
            &included,
            &word_only,
            None,
        )
        .is_err());
    }

    #[test]
    fn configuration_uses_each_edition_sku_and_its_catalog_app_list() {
        let cases = [
            (
                "O365ProPlusRetail",
                "retail",
                ["Word", "Excel", "PowerPoint"].map(str::to_owned).to_vec(),
                ["Word", "Excel"].map(str::to_owned).to_vec(),
                r#"<Product ID="O365ProPlusRetail">"#,
                r#"<ExcludeApp ID="PowerPoint" />"#,
            ),
            (
                "ProPlus2019Retail",
                "retail",
                ["Word", "Excel"].map(str::to_owned).to_vec(),
                ["Excel"].map(str::to_owned).to_vec(),
                r#"<Product ID="ProPlus2019Retail">"#,
                r#"<ExcludeApp ID="Word" />"#,
            ),
            (
                "VisioPro2021Retail",
                "retail",
                ["Visio"].map(str::to_owned).to_vec(),
                ["Visio"].map(str::to_owned).to_vec(),
                r#"<Product ID="VisioPro2021Retail">"#,
                "",
            ),
        ];

        for (sku, channel, included, selected, expected_product, expected_exclusion) in cases {
            let xml = build_configuration(
                sku,
                channel,
                "en-us",
                InstallArchitecture::X64,
                &included,
                &selected,
                None,
            )
            .unwrap();

            assert!(xml.contains(expected_product));
            if expected_exclusion.is_empty() {
                assert!(!xml.contains("<ExcludeApp"));
            } else {
                assert!(xml.contains(expected_exclusion));
            }
        }
    }

    #[test]
    fn volume_channel_tracks_the_catalog_sku_year() {
        let included = ["Word", "Excel"].map(str::to_owned);
        let selected = ["Word"].map(str::to_owned);

        for (sku, expected_channel) in [
            ("ProPlus2021Volume", "PerpetualVL2021"),
            ("ProPlus2024Volume", "PerpetualVL2024"),
            ("ProPlus2028Volume", "PerpetualVL2028"),
        ] {
            let xml = build_configuration(
                sku,
                "volume",
                "en-us",
                InstallArchitecture::X64,
                &included,
                &selected,
                None,
            )
            .unwrap();
            assert!(xml.contains(&format!(r#"Channel="{expected_channel}""#)));
        }
    }

    #[test]
    fn volume_editions_without_a_year_are_rejected_for_partial_install() {
        assert!(matches!(
            odt_channel("ProPlusVolume", "volume"),
            Err(OdtError::UnsupportedEdition(_))
        ));
    }

    #[test]
    fn resolves_the_current_official_odt_download_link_without_pinning_a_version() {
        let url = parse_odt_download_url(
            r#"<a href="https://download.microsoft.com/download/example/officedeploymenttool_20527-20150.exe">Download</a>"#,
        )
        .unwrap();
        assert!(url.path().ends_with("officedeploymenttool_20527-20150.exe"));
        assert!(parse_odt_download_url(
            r#"<a href="https://example.invalid/officedeploymenttool_20527-20150.exe">Download</a>"#
        )
        .is_err());
    }
}
