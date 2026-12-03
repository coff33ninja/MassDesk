import { vi } from "vitest"
import type { NativeClient } from "@/app/store"
import type { CatalogView, DownloadJob, Inventory } from "@/lib/contracts"

export function makeCatalogView(error: string | null = null): CatalogView {
  const source = {
    url: "https://massgrave.dev/office_c2r_links",
    fetched_at_unix: 1_700_000_000,
    sha256: "a".repeat(64),
  }
  return {
    snapshot: {
      source,
      locales: { "pt-pt": "Portuguese (Portugal)", "en-us": "English" },
      products: {
        "office-2024": { id: "office-2024", family: "Office", generation: "2024" },
        "visio-2024": { id: "visio-2024", family: "Visio", generation: "2024" },
      },
      editions: {
        "office-2024-proplus": {
          id: "office-2024-proplus",
          product_id: "office-2024",
          sku: "ProPlus2024Retail",
          channel: "Current",
          included_apps: ["Word", "Excel", "PowerPoint"],
          locales: ["pt-pt", "en-us"],
        },
        "visio-2024-pro": {
          id: "visio-2024-pro",
          product_id: "visio-2024",
          sku: "VisioPro2024Retail",
          channel: "Current",
          included_apps: ["Visio"],
          locales: ["pt-pt"],
        },
      },
      variants: {
        "v-online-pt-x64": {
          id: "v-online-pt-x64",
          edition_id: "office-2024-proplus",
          locale: "pt-pt",
          architecture: "x64",
          media: "online",
          url: "https://c2rsetup.officeapps.live.com/c2r/download.aspx?ProductreleaseID=ProPlus2024Retail",
          source_sha256: "a".repeat(64),
        },
        "v-online-en-x64": {
          id: "v-online-en-x64",
          edition_id: "office-2024-proplus",
          locale: "en-us",
          architecture: "x64",
          media: "online",
          url: "https://c2rsetup.officeapps.live.com/c2r/download.aspx?ProductreleaseID=ProPlus2024Retail&language=en-us",
          source_sha256: "a".repeat(64),
        },
        "v-offline-pt-dual": {
          id: "v-offline-pt-dual",
          edition_id: "office-2024-proplus",
          locale: "pt-pt",
          architecture: "dual",
          media: "offline",
          url: "https://officecdn.microsoft.com/db/ProPlus2024Retail.img",
          source_sha256: "a".repeat(64),
        },
        "v-visio-pt-x64": {
          id: "v-visio-pt-x64",
          edition_id: "visio-2024-pro",
          locale: "pt-pt",
          architecture: "x64",
          media: "online",
          url: "https://c2rsetup.officeapps.live.com/c2r/download.aspx?ProductreleaseID=VisioPro2024Retail",
          source_sha256: "a".repeat(64),
        },
      },
      unresolved: [],
      resolved_matrix_cells: [],
      withheld: [],
    },
    source: {
      revision: 2,
      attemptedAt: 1_700_000_100,
      attemptedRevision: null,
      error,
    },
  }
}

export function createMockClient(overrides: Partial<NativeClient> = {}): NativeClient {
  const noopUnlisten = async () => () => {}
  const emptyInv: Inventory = { observedAt: 1_700_000_050, products: [], windows: null }
  return {
    getCatalog: vi.fn(async () => makeCatalogView()),
    refreshCatalog: vi.fn(async () => makeCatalogView()),
    listDownloads: vi.fn(async () => []),
    startDownload: vi.fn(async (variantId, installArchitecture): Promise<DownloadJob> => {
      const view = overrides.getCatalog ? await overrides.getCatalog() : makeCatalogView()
      const variant = view.snapshot!.variants[variantId]!
      const edition = view.snapshot!.editions[variant.edition_id]!
      return {
        id: "dl-1",
        variantId,
        productId: edition.product_id,
        editionId: edition.id,
        installArchitecture,
        variant,
        catalogRevision: view.snapshot!.source,
        jobDir: "job-dl-1",
        fileName:
          variant.media === "offline"
            ? `${edition.sku}.img`
            : "OfficeSetup.exe",
        selectedApps: null,
        phase: "downloading",
        downloadedBytes: 0,
        totalBytes: 1000,
        bytesPerSec: null,
        etag: null,
        lastModified: null,
        error: null,
        createdAt: 100,
        updatedAt: 100,
      }
    }),
    saveDownloadSelection: vi.fn(async (jobId, selectedApps) => {
      const jobs = overrides.listDownloads ? await overrides.listDownloads() : []
      const job = jobs.find((entry) => entry.id === jobId)
      if (!job) throw new Error("Download job not found")
      return { ...job, selectedApps }
    }),
    pauseDownload: vi.fn(),
    resumeDownload: vi.fn(),
    restartDownload: vi.fn(),
    cancelDownload: vi.fn(),
    getInventory: vi.fn(async () => emptyInv),
    checkInstallConflict: vi.fn(async () => null),
    checkSelectionConflict: vi.fn(async () => null),
    installJob: vi.fn(),
    listOperations: vi.fn(async () => []),
    reconcileOperations: vi.fn(async () => ({
      updatedOperations: 0,
      dismountedImages: 0,
      cleanedJobs: 0,
      warnings: [],
    })),
    getArtifactProvenance: vi.fn(async () => []),
    getLatestDiagnostic: vi.fn(async () => null),
    diagnose: vi.fn(),
    activateOffice: vi.fn(),
    activateWindows: vi.fn(),
    exportRedactedReport: vi.fn(async () => "redacted"),
    getPreferences: vi.fn(async () => ({
      theme: "dark",
      language: "pt-PT",
      downloadsDir: "C:\\Users\\Test\\AppData\\Local\\MassDesk\\Downloads",
      customDownloadsOverride: false,
    })),
    setPreferences: vi.fn(async (theme, language) => ({
      theme,
      language,
      downloadsDir: "C:\\Users\\Test\\AppData\\Local\\MassDesk\\Downloads",
      customDownloadsOverride: false,
    })),
    chooseDownloadsFolder: vi.fn(async () => null),
    resetDownloadsFolder: vi.fn(async () => ({
      theme: "dark",
      language: "pt-PT",
      downloadsDir: "C:\\Users\\Test\\AppData\\Local\\MassDesk\\Downloads",
      customDownloadsOverride: false,
    })),
    cleanupDownloadFiles: vi.fn(async () => ({ removed_files: 0, reclaimed_bytes: 0 })),
    openWindowsAppsSettings: vi.fn(async () => {}),
    onJobChanged: vi.fn(noopUnlisten),
    onOperationChanged: vi.fn(noopUnlisten),
    onInventoryChanged: vi.fn(noopUnlisten),
    onSourceChanged: vi.fn(noopUnlisten),
    ...overrides,
  }
}
