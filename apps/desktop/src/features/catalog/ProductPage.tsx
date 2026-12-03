import { useEffect, useMemo, useRef, useState } from "react"
import { Link, Navigate, useLocation, useNavigate, useParams } from "react-router-dom"
import {
  ArrowLeftIcon,
  CaretDownIcon,
  CheckIcon,
  CloudArrowDownIcon,
  DiscIcon,
  DownloadSimpleIcon,
  KeyIcon,
  SlidersHorizontalIcon,
  WarningCircleIcon,
} from "@phosphor-icons/react"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card"
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible"
import { Field, FieldLabel } from "@/components/ui/field"
import { Progress } from "@/components/ui/progress"
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Separator } from "@/components/ui/separator"
import { ProductIcon, ProductStatusBadge } from "@/components/ProductStatusBadge"
import { InstallConflictNotice } from "@/components/InstallConflictNotice"
import { useI18n } from "@/app/i18n"
import { useAppStore } from "@/app/store"
import type { InstallArchitecture, InstallConflict, Media } from "@/lib/contracts"
import {
  allowedArchitecturesForVariant,
  buildCatalogProducts,
  formatBytes,
  formatEditionLabel,
  formatLocaleLabel,
} from "./model"
import { groupCatalogProducts } from "./catalog-groups"
import { resolveProductSelection } from "./product-selection"

type ProductNavigationState = {
  catalogPath?: string
  focusVersion?: boolean
  installJobId?: string
  selection?: { locale: string; architecture: InstallArchitecture; media: Media }
}

function Choice({
  label,
  value,
  onChange,
  options,
}: {
  label: string
  value: string
  onChange: (v: string) => void
  options: [string, string][]
}) {
  const locked = options.length <= 1
  if (locked) {
    return (
      <Field>
        <FieldLabel>{label}</FieldLabel>
        <p className="choice-value">{options[0]?.[1] ?? "—"}</p>
      </Field>
    )
  }
  return (
    <Field>
      <FieldLabel>{label}</FieldLabel>
      <Select value={value} onValueChange={onChange}>
        <SelectTrigger className="w-full" aria-label={label}>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectGroup>
            {options.map(([id, text]) => (
              <SelectItem value={id} key={id}>
                {text}
              </SelectItem>
            ))}
          </SelectGroup>
        </SelectContent>
      </Select>
    </Field>
  )
}

export default function ProductPage() {
  const params = useParams()
  const id = params["*"] ?? params.id ?? ""
  const { t, language } = useI18n()
  const navigate = useNavigate()
  const location = useLocation()
  const routeState = location.state as ProductNavigationState | null
  const versionChoice = useRef<HTMLFieldSetElement>(null)
  const {
    loading,
    catalogView,
    jobs,
    inventory,
    activatingTarget,
    downloadsError,
    activationError,
    startDownloadJob,
    resumeDownloadJob,
    restartDownloadJob,
    checkSelectionConflict,
    runOfficeActivation,
    openAppsSettings,
  } = useAppStore()

  const products = useMemo(
    () => buildCatalogProducts(catalogView?.snapshot ?? null),
    [catalogView?.snapshot],
  )
  const product = products.find((p) => p.id === id) ?? null
  const versions = useMemo(
    () =>
      groupCatalogProducts(products).find(
        (group) => group.key === product?.product.family.trim().toLowerCase(),
      )?.products ?? [],
    [products, product],
  )
  const observedProduct = useMemo(
    () =>
      inventory.products.find(
        (observed) =>
          observed.productId === id &&
          observed.installation === "confirmed" &&
          !observed.includedInSuite,
      ) ?? null,
    [inventory.products, id],
  )
  const observedEdition =
    product?.editions.find((edition) => edition.id === observedProduct?.editionId) ??
    product?.editions.find(
      (edition) =>
        observedProduct?.sku && edition.sku.toLowerCase() === observedProduct.sku.toLowerCase(),
    ) ??
    null

  const defaultLocale = useMemo(() => {
    if (!product) return "pt-pt"
    const locales = Array.from(new Set(product.variants.map((v) => v.locale)))
    const preferred = language.toLowerCase()
    if (locales.includes(preferred)) return preferred
    if (locales.includes("pt-pt")) return "pt-pt"
    if (locales.includes("en-us")) return "en-us"
    return locales[0] ?? "pt-pt"
  }, [product, language])

  const [editionId, setEditionId] = useState("")
  const [locale, setLocale] = useState(routeState?.selection?.locale ?? "")
  const [arch, setArch] = useState<InstallArchitecture | null>(
    routeState?.selection?.architecture ?? null,
  )
  const preferredArch = arch ?? inventory.products.find(
    (item) => item.installation === "confirmed" && !item.includedInSuite && item.architecture,
  )?.architecture ?? "x64"
  const [media, setMedia] = useState<Media>(routeState?.selection?.media ?? "online")
  const [conflict, setConflict] = useState<InstallConflict | null>(null)
  const [checkingConflict, setCheckingConflict] = useState(true)

  const selection = useMemo(() => {
    if (!product) return { edition: null, variant: null, installArchitecture: preferredArch }
    return resolveProductSelection(product, {
      editionId: editionId || observedEdition?.id || "",
      locale: locale || defaultLocale,
      architecture: preferredArch,
      media,
    })
  }, [product, editionId, observedEdition, locale, preferredArch, media, defaultLocale])

  const selectedEditionId = selection.edition?.id ?? ""
  const activeVariant = selection.variant
  const effectiveArch = selection.installArchitecture
  const selectedLocale = activeVariant?.locale ?? defaultLocale
  const selectedMedia = activeVariant?.media ?? media

  const matchingJob = useMemo(
    () =>
      activeVariant
        ? (jobs.find(
            (j) =>
              j.variantId === activeVariant.id &&
              j.installArchitecture === effectiveArch &&
              j.phase !== "cancelled",
          ) ?? null)
        : null,
    [jobs, activeVariant, effectiveArch],
  )

  useEffect(() => {
    let active = true
    if (selectedEditionId && !observedProduct) {
      setCheckingConflict(true)
      checkSelectionConflict(selectedEditionId, effectiveArch)
        .then((res) => {
          if (active) setConflict(res)
        })
        .catch(() => {
          if (active) setConflict(null)
        })
        .finally(() => {
          if (active) setCheckingConflict(false)
        })
    } else {
      setConflict(null)
      setCheckingConflict(false)
    }
    return () => {
      active = false
    }
  }, [selectedEditionId, effectiveArch, observedProduct, inventory.products, checkSelectionConflict])

  useEffect(() => {
    if (routeState?.focusVersion) {
      versionChoice.current?.querySelector<HTMLInputElement>("input:checked")?.focus({ preventScroll: true })
    }
  }, [id, loading, routeState?.focusVersion])

  if (loading) {
    return <div className="page">{t("detail.prepareDownload")}</div>
  }
  if (!product) {
    return <Navigate to={id.startsWith("sku:") ? "/activation" : "/catalog"} replace />
  }

  const localeMap = catalogView?.snapshot?.locales ?? {}
  const editionOptions: [string, string][] = product.editions
    .filter((edition) => product.variants.some((variant) => variant.edition_id === edition.id))
    .map((ed) => [ed.id, formatEditionLabel(ed.sku, ed.channel)])
  const availableLocales = Array.from(
    new Set(
      product.variants.filter((v) => v.edition_id === selectedEditionId).map((v) => v.locale),
    ),
  )
  const localeOptions: [string, string][] = availableLocales.map((code) => [
    code,
    formatLocaleLabel(localeMap[code] || code),
  ])

  const mediaTypes = Array.from(
    new Set(
      product.variants
        .filter((v) => v.edition_id === selectedEditionId && v.locale === selectedLocale)
        .map((v) => v.media),
    ),
  )
  const mediaOptions: [string, string][] = (
    mediaTypes.length ? [...mediaTypes].sort((a, b) => Number(a === "offline") - Number(b === "offline")) : (["online"] as Media[])
  ).map((m) => [m, m === "offline" ? t("detail.mediaOffline") : t("detail.mediaOnline")])

  const archPool = product.variants.filter(
    (v) =>
      v.edition_id === selectedEditionId &&
      v.locale === selectedLocale &&
      v.media === selectedMedia,
  )
  const allowedArches = Array.from(
    new Set(archPool.flatMap((v) => allowedArchitecturesForVariant(v))),
  )
  const archOptions: [string, string][] = (
    allowedArches.length ? allowedArches : (["x64"] as InstallArchitecture[])
  ).map((a) => [a, a === "x86" ? t("detail.arch32") : t("detail.arch64")])

  const selectedEdition = observedProduct ? observedEdition : selection.edition
  const currentEditionLabel = selectedEdition
    ? formatEditionLabel(selectedEdition.sku, selectedEdition.channel)
    : t("detail.installedEditionUnknown")
  const includedApps = selectedEdition
    ? product.apps.filter((app) =>
        selectedEdition.included_apps.some((name) => name.trim().toLowerCase() === app.key),
      )
    : []

  const changeVersion = (productId: string) => {
    navigate(`/product/${productId}`, {
      state: {
        catalogPath: routeState?.catalogPath,
        focusVersion: true,
        selection: { locale: selectedLocale, architecture: effectiveArch, media: selectedMedia },
      } satisfies ProductNavigationState,
    })
  }

  const isInstalled = Boolean(observedProduct)
  const isActivated = observedProduct?.license === "confirmed"

  let primaryLabel = t("detail.download")
  if (isInstalled)
    primaryLabel = isActivated ? t("activation.reactivate") : t("detail.activateOffice")
  else if (matchingJob?.phase === "completed") primaryLabel = t("detail.install")
  else if (matchingJob?.phase === "downloading" || matchingJob?.phase === "queued")
    primaryLabel = t("detail.viewDownload")
  else if (matchingJob?.phase === "paused") primaryLabel = t("detail.resume")
  else if (matchingJob?.phase === "restartRequired") primaryLabel = t("detail.restart")

  const handlePrimary = async () => {
    if (isInstalled) {
      await runOfficeActivation()
      return
    }
    if (!activeVariant) return

    if (matchingJob?.phase === "completed") {
      navigate("/downloads", { state: { installJobId: matchingJob.id } satisfies ProductNavigationState })
      return
    }

    navigate("/downloads")
    if (matchingJob?.phase === "paused") {
      await resumeDownloadJob(matchingJob.id)
    } else if (matchingJob?.phase === "restartRequired") {
      await restartDownloadJob(matchingJob.id)
    } else if (matchingJob?.phase !== "downloading" && matchingJob?.phase !== "queued") {
      await startDownloadJob(activeVariant.id, effectiveArch)
    }
  }

  const pageError = downloadsError || activationError
  const knownPct =
    matchingJob && matchingJob.totalBytes !== null && matchingJob.totalBytes > 0
      ? Math.min(100, Math.floor((matchingJob.downloadedBytes / matchingJob.totalBytes) * 100))
      : null

  const downloadDone = isInstalled || matchingJob?.phase === "completed"
  const installDone = isInstalled
  const activateDone = isActivated
  const steps = [
    {
      num: 1,
      title: t("detail.stepDownloadTitle"),
      body: t("detail.stepDownloadBody"),
      state: downloadDone
        ? ("done" as const)
        : matchingJob && matchingJob.phase !== "cancelled"
          ? ("active" as const)
          : ("active" as const),
    },
    {
      num: 2,
      title: t("detail.stepInstallTitle"),
      body: t("detail.stepInstallBody"),
      state: installDone
        ? ("done" as const)
        : downloadDone
          ? ("active" as const)
          : ("pending" as const),
    },
    {
      num: 3,
      title: t("detail.stepActivateTitle"),
      body: t("detail.stepActivateBody"),
      state: activateDone
        ? ("done" as const)
        : installDone
          ? ("active" as const)
          : ("pending" as const),
    },
  ]

  return (
    <div className="page">
      <Button variant="ghost" size="sm" className="catalog-back" asChild>
        <Link to={routeState?.catalogPath ?? "/catalog"}>
          <ArrowLeftIcon aria-hidden="true" />
          {t("nav.backToCatalog")}
        </Link>
      </Button>
      <section className={`detail-banner cover-${product.icon}`}>
        <div>
          <span>{product.kind === "suite" ? t("detail.suiteLabel") : t("detail.appLabel")}</span>
          <h1>{product.title}</h1>
          <p>{currentEditionLabel}</p>
        </div>
        <ProductIcon name={product.icon} />
      </section>

      {pageError && (
        <Alert variant="destructive" className="mb-6">
          <WarningCircleIcon />
          <AlertTitle>{t("status.failed")}</AlertTitle>
          <AlertDescription>{pageError}</AlertDescription>
        </Alert>
      )}

      <div className="detail-layout">
        <section>
          <div className="section-heading">
            <h2>{isInstalled ? t("detail.openAppNote") : t("detail.prepareDownload")}</h2>
            <ProductStatusBadge productId={product.id} scope="detail" />
          </div>

          <div className="product-choices">
            <fieldset className="version-choice" ref={versionChoice}>
              <legend>{t("detail.version")}</legend>
              <div className="version-options">
                {versions.length === 1 ? (
                  <p className="choice-value">{product.year}</p>
                ) : versions.map((version) => (
                  <label key={version.id} className="version-option">
                    <input
                      type="radio"
                      name="product-version"
                      value={version.id}
                      checked={product.id === version.id}
                      onChange={() => changeVersion(version.id)}
                    />
                    <span>{version.year}</span>
                  </label>
                ))}
              </div>
            </fieldset>
            {!isInstalled && (
              <Choice
                label={t("detail.language")}
                value={selectedLocale}
                onChange={setLocale}
                options={localeOptions}
              />
            )}
          </div>

          {!isInstalled && (
            <Collapsible className="advanced-options" defaultOpen={false}>
              <CollapsibleTrigger asChild>
                <button className="advanced-trigger">
                  <span className="advanced-title">
                    <SlidersHorizontalIcon aria-hidden="true" />
                    {t("detail.advancedOptions")}
                  </span>
                  <CaretDownIcon className="advanced-caret" aria-hidden="true" />
                </button>
              </CollapsibleTrigger>
              <CollapsibleContent>
                <div className="advanced-content">
                  <Choice
                    label={t("detail.edition")}
                    value={selectedEditionId}
                    onChange={setEditionId}
                    options={editionOptions}
                  />
                  <fieldset className="architecture-choice">
                    <legend>{t("detail.architecture")}</legend>
                    {archOptions.length === 1 ? (
                      <p className="choice-value">{archOptions[0][1]}</p>
                    ) : (
                      <div className="architecture-options">
                        {archOptions.map(([value, label]) => (
                          <label key={value}>
                            <input
                              type="radio"
                              name="architecture"
                              value={value}
                              checked={effectiveArch === value}
                              onChange={() => setArch(value as InstallArchitecture)}
                            />
                            <span>{label}</span>
                          </label>
                        ))}
                      </div>
                    )}
                  </fieldset>
                  <fieldset className="media-choice">
                    <legend>{t("detail.fileType")}</legend>
                    {mediaOptions.length === 1 ? (
                      <p className="choice-value">{mediaOptions[0][1]}</p>
                    ) : (
                      <div className="media-options">
                        {mediaOptions.map(([value, label]) => (
                          <label key={value}>
                            <input
                              type="radio"
                              name="media"
                              value={value}
                              checked={selectedMedia === value}
                              onChange={() => setMedia(value as Media)}
                            />
                            <span className="media-option-body">
                              {value === "online" ? (
                                <CloudArrowDownIcon aria-hidden="true" />
                              ) : (
                                <DiscIcon aria-hidden="true" />
                              )}
                              <span>{label}</span>
                              <CheckIcon className="media-selected" aria-hidden="true" />
                            </span>
                          </label>
                        ))}
                      </div>
                    )}
                  </fieldset>
                </div>
              </CollapsibleContent>
            </Collapsible>
          )}

          {conflict && !isInstalled && (
            <InstallConflictNotice conflict={conflict}>
              <Button variant="outline" size="sm" onClick={openAppsSettings}>
                {t("detail.openWindowsApps")}
              </Button>
            </InstallConflictNotice>
          )}

          <div className="install-action">
            <Button
              size="lg"
              variant={isInstalled && isActivated ? "secondary" : "default"}
              onClick={handlePrimary}
              disabled={
                activatingTarget === "office" || (!isInstalled && (!activeVariant || checkingConflict || Boolean(conflict)))
              }
            >
              {isInstalled && !isActivated && <KeyIcon data-icon="inline-start" />}
              {!isInstalled && <DownloadSimpleIcon data-icon="inline-start" />}
              {activatingTarget === "office" ? t("detail.activating") : primaryLabel}
            </Button>
            {!isInstalled && (
              <Button variant="outline" size="lg" asChild>
                <Link to="/downloads">{t("detail.viewDownloads")}</Link>
              </Button>
            )}
          </div>

          {!isInstalled &&
            matchingJob &&
            (matchingJob.phase === "downloading" || matchingJob.phase === "queued") && (
              <div className="inline-progress">
                <Progress value={knownPct ?? undefined} aria-label={product.title} />
                <span>
                  {knownPct !== null
                    ? `${knownPct}% (${formatBytes(matchingJob.downloadedBytes)} / ${formatBytes(matchingJob.totalBytes!)})`
                    : `${formatBytes(matchingJob.downloadedBytes)} (${t("downloads.unknownTotal")})`}
                </span>
              </div>
            )}

          {isInstalled ? (
            <p className="detail-hint">{t("detail.officeScopeHint")}</p>
          ) : (
            <p className="detail-hint">
              {selectedMedia === "offline" ? t("detail.offlineHint") : t("detail.onlineHint")}
            </p>
          )}

          <Separator />

          <section className="included">
            <h2>{t("detail.includedApps")}</h2>
            {includedApps.length > 0 ? (
              <div className="app-list">
                {includedApps.map((app) => (
                  <div key={app.key}>
                    <ProductIcon name={app.icon} />
                    <span>{app.label}</span>
                  </div>
                ))}
              </div>
            ) : (
              <p className="detail-hint">{t("detail.includedAppsUnknown")}</p>
            )}
          </section>
        </section>

        <aside>
          <Card className="steps-card">
            <CardHeader>
              <CardTitle>{t("detail.stepsTitle")}</CardTitle>
            </CardHeader>
            <CardContent>
              <ol className="stepper">
                {steps.map((step) => (
                  <li
                    key={step.num}
                    data-state={step.state}
                    aria-current={step.state === "active" ? "step" : undefined}
                  >
                    <span className="stepper-marker" aria-hidden="true">
                      {step.state === "done" ? <CheckIcon weight="bold" /> : step.num}
                    </span>
                    <div className="stepper-copy">
                      <strong>{step.title}</strong>
                      <span>{step.body}</span>
                    </div>
                  </li>
                ))}
              </ol>
            </CardContent>
          </Card>
        </aside>
      </div>
    </div>
  )
}
