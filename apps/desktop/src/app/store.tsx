import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react"
import { toast } from "sonner"
import * as defaultClient from "@/lib/native-client"
import type {
  ArtifactProvenance,
  CatalogView,
  CleanupSummary,
  DiagnosticObservation,
  DownloadJob,
  InstallArchitecture,
  InstallConflict,
  Inventory,
  Operation,
  UserPreferences,
} from "@/lib/contracts"
import { useI18n, type Language } from "./i18n"

export type NativeClient = typeof defaultClient

type AppStoreValue = {
  client: NativeClient
  loading: boolean
  catalogView: CatalogView | null
  jobs: DownloadJob[]
  inventory: Inventory
  operations: Operation[]
  diagnostic: DiagnosticObservation | null
  provenance: ArtifactProvenance[]
  preferences: UserPreferences | null
  refreshingCatalog: boolean
  runningDiagnostics: boolean
  activatingTarget: "office" | "windows" | null
  catalogError: string | null
  downloadsError: string | null
  activationError: string | null
  settingsError: string | null
  refreshCatalogNow: () => Promise<void>
  startDownloadJob: (variantId: string, arch: InstallArchitecture) => Promise<void>
  saveDownloadSelectionJob: (jobId: string, selectedApps: string[]) => Promise<DownloadJob | null>
  pauseDownloadJob: (jobId: string) => Promise<void>
  resumeDownloadJob: (jobId: string) => Promise<void>
  restartDownloadJob: (jobId: string) => Promise<void>
  cancelDownloadJob: (jobId: string, deleteFiles: boolean) => Promise<void>
  checkConflict: (jobId: string) => Promise<InstallConflict | null>
  checkSelectionConflict: (editionId: string, arch: InstallArchitecture) => Promise<InstallConflict | null>
  installDownloadJob: (jobId: string, acknowledgeConflict: boolean) => Promise<Operation | null>
  runDiagnostics: () => Promise<void>
  runOfficeActivation: () => Promise<void>
  runWindowsActivation: () => Promise<void>
  cleanupDownloads: () => Promise<CleanupSummary | null>
  updatePreferences: (theme: string, language: Language) => Promise<void>
  pickDownloadsFolder: () => Promise<void>
  resetDownloadsFolderPref: () => Promise<void>
  openAppsSettings: () => Promise<void>
  exportReport: (reportRef: string) => Promise<string | null>
}

const AppStoreContext = createContext<AppStoreValue | null>(null)

function errMsg(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function localizedInstallError(message: string, t: (key: string, values?: Record<string, string | number>) => string): string {
  if (message === "app_selection_empty") return t("downloads.selectionEmpty")
  if (message === "app_selection_unavailable") return t("downloads.selectionUnavailable")
  if (message === "app_selection_invalid") return t("downloads.selectionInvalid")
  if (message.startsWith("app_selection_unsupported:")) {
    return t("downloads.selectionUnsupported", {
      app: message.slice("app_selection_unsupported:".length),
    })
  }
  if (message.startsWith("app_selection_unsupported_edition:")) {
    return t("downloads.selectionUnsupportedEdition", {
      edition: message.slice("app_selection_unsupported_edition:".length),
    })
  }
  if (message === "app_selection_existing_office") return t("downloads.selectionExistingOffice")
  if (message === "odt_offline_source_unavailable") return t("downloads.odtOfflineSourceUnavailable")
  if (message.startsWith("odt_unavailable:")) return t("downloads.odtUnavailable")
  return message
}

export function AppStoreProvider({
  client = defaultClient,
  children,
}: {
  client?: NativeClient
  children: ReactNode
}) {
  const { setLanguage, t } = useI18n()
  const [loading, setLoading] = useState(true)
  const [catalogView, setCatalogView] = useState<CatalogView | null>(null)
  const [jobs, setJobs] = useState<DownloadJob[]>([])
  const [inventory, setInventory] = useState<Inventory>({
    observedAt: null,
    products: [],
    windows: null,
  })
  const [operations, setOperations] = useState<Operation[]>([])
  const [diagnostic, setDiagnostic] = useState<DiagnosticObservation | null>(null)
  const [provenance, setProvenance] = useState<ArtifactProvenance[]>([])
  const [preferences, setPreferences] = useState<UserPreferences | null>(null)

  const [refreshingCatalog, setRefreshingCatalog] = useState(false)
  const [runningDiagnostics, setRunningDiagnostics] = useState(false)
  const [activatingTarget, setActivatingTarget] = useState<"office" | "windows" | null>(null)

  const [catalogError, setCatalogError] = useState<string | null>(null)
  const [downloadsError, setDownloadsError] = useState<string | null>(null)
  const [activationError, setActivationError] = useState<string | null>(null)
  const [settingsError, setSettingsError] = useState<string | null>(null)

  const clientRef = useRef(client)
  clientRef.current = client

  useEffect(() => {
    let mounted = true
    const c = clientRef.current

    async function hydrate() {
      try {
        const [cat, dl, inv, ops, diag, prov, prefs] = await Promise.all([
          c.getCatalog(),
          c.listDownloads(),
          c.getInventory(),
          c.listOperations(),
          c.getLatestDiagnostic(),
          c.getArtifactProvenance(),
          c.getPreferences(),
        ])
        if (!mounted) return
        setCatalogView(cat)
        setJobs(dl)
        setInventory(inv)
        setOperations(ops)
        setDiagnostic(diag)
        setProvenance(prov)
        setPreferences(prefs)
        if (prefs.language === "pt-PT" || prefs.language === "en") {
          setLanguage(prefs.language)
        }
      } catch (err) {
        if (mounted) {
          setCatalogError(errMsg(err))
        }
      } finally {
        if (mounted) setLoading(false)
      }
    }

    hydrate()

    const unlistenPromises = [
      c.onJobChanged((event) => {
        setJobs((prev) => {
          const idx = prev.findIndex((j) => j.id === event.data.id)
          if (idx === -1) return [event.data, ...prev]
          const next = [...prev]
          next[idx] = event.data
          return next
        })
      }),
      c.onOperationChanged((event) => {
        setOperations((prev) => {
          const idx = prev.findIndex((op) => op.id === event.data.id)
          if (idx === -1) return [event.data, ...prev]
          const next = [...prev]
          next[idx] = event.data
          return next
        })
      }),
      c.onInventoryChanged((event) => {
        setInventory(event.data)
        c.getLatestDiagnostic()
          .then((diag) => {
            if (diag) setDiagnostic(diag)
          })
          .catch(() => {})
      }),
      c.onSourceChanged((event) => {
        setCatalogView((prev) =>
          prev
            ? { ...prev, source: event.data }
            : { snapshot: null, source: event.data },
        )
        if (!event.data.error) {
          c.getCatalog().then(setCatalogView).catch(() => {})
          c.getInventory().then(setInventory).catch(() => {})
        }
      }),
    ]

    return () => {
      mounted = false
      Promise.all(unlistenPromises).then((fns) => fns.forEach((fn) => fn()))
    }
  }, [setLanguage])

  const refreshCatalogNow = useCallback(async () => {
    setRefreshingCatalog(true)
    setCatalogError(null)
    try {
      const updated = await clientRef.current.refreshCatalog()
      setCatalogView(updated)
      if (updated.source.error) {
        setCatalogError(updated.source.error)
      } else {
        clientRef.current.getInventory().then(setInventory).catch(() => {})
      }
    } catch (err) {
      const msg = errMsg(err)
      setCatalogError(msg)
      toast.error(msg)
    } finally {
      setRefreshingCatalog(false)
    }
  }, [])

  const startDownloadJob = useCallback(
    async (variantId: string, arch: InstallArchitecture) => {
      setDownloadsError(null)
      try {
        const job = await clientRef.current.startDownload(variantId, arch)
        setJobs((prev) => [job, ...prev.filter((j) => j.id !== job.id)])
      } catch (err) {
        const msg = errMsg(err)
        setDownloadsError(msg)
        toast.error(msg)
      }
    },
    [],
  )

  const saveDownloadSelectionJob = useCallback(
    async (jobId: string, selectedApps: string[]) => {
      setDownloadsError(null)
      try {
        const updated = await clientRef.current.saveDownloadSelection(jobId, selectedApps)
        setJobs((prev) => prev.map((job) => (job.id === jobId ? updated : job)))
        return updated
      } catch (err) {
        const msg = localizedInstallError(errMsg(err), t)
        setDownloadsError(msg)
        toast.error(msg)
        return null
      }
    },
    [t],
  )

  const pauseDownloadJob = useCallback(async (jobId: string) => {
    setDownloadsError(null)
    try {
      const updated = await clientRef.current.pauseDownload(jobId)
      setJobs((prev) => prev.map((j) => (j.id === jobId ? updated : j)))
    } catch (err) {
      const msg = errMsg(err)
      setDownloadsError(msg)
      toast.error(msg)
    }
  }, [])

  const resumeDownloadJob = useCallback(async (jobId: string) => {
    setDownloadsError(null)
    try {
      const updated = await clientRef.current.resumeDownload(jobId)
      setJobs((prev) => prev.map((j) => (j.id === jobId ? updated : j)))
    } catch (err) {
      const msg = errMsg(err)
      setDownloadsError(msg)
      toast.error(msg)
    }
  }, [])

  const restartDownloadJob = useCallback(async (jobId: string) => {
    setDownloadsError(null)
    try {
      const updated = await clientRef.current.restartDownload(jobId)
      setJobs((prev) => prev.map((j) => (j.id === jobId ? updated : j)))
    } catch (err) {
      const msg = errMsg(err)
      setDownloadsError(msg)
      toast.error(msg)
    }
  }, [])

  const cancelDownloadJob = useCallback(
    async (jobId: string, deleteFiles: boolean) => {
      setDownloadsError(null)
      try {
        const updated = await clientRef.current.cancelDownload(jobId, deleteFiles)
        setJobs((prev) => prev.map((j) => (j.id === jobId ? updated : j)))
      } catch (err) {
        const msg = errMsg(err)
        setDownloadsError(msg)
        toast.error(msg)
      }
    },
    [],
  )

  const checkConflict = useCallback(async (jobId: string) => {
    return clientRef.current.checkInstallConflict(jobId)
  }, [])

  const checkSelectionConflict = useCallback(async (editionId: string, arch: InstallArchitecture) => {
    return clientRef.current.checkSelectionConflict(editionId, arch)
  }, [])

  const installDownloadJob = useCallback(
    async (jobId: string, acknowledgeConflict: boolean) => {
      setDownloadsError(null)
      try {
        const op = await clientRef.current.installJob(jobId, acknowledgeConflict)
        setOperations((prev) => [op, ...prev.filter((o) => o.id !== op.id)])
        return op
      } catch (err) {
        const msg = localizedInstallError(errMsg(err), t)
        setDownloadsError(msg)
        toast.error(msg)
        return null
      }
    },
    [t],
  )

  const runDiagnostics = useCallback(async () => {
    setRunningDiagnostics(true)
    setActivationError(null)
    try {
      const obs = await clientRef.current.diagnose()
      setDiagnostic(obs)
      const inv = await clientRef.current.getInventory()
      setInventory(inv)
    } catch (err) {
      const msg = errMsg(err)
      setActivationError(msg)
      toast.error(msg)
    } finally {
      setRunningDiagnostics(false)
    }
  }, [])

  const runOfficeActivation = useCallback(async () => {
    setActivatingTarget("office")
    setActivationError(null)
    try {
      const op = await clientRef.current.activateOffice()
      setOperations((prev) => [op, ...prev.filter((o) => o.id !== op.id)])
      const [diag, inv] = await Promise.all([
        clientRef.current.getLatestDiagnostic(),
        clientRef.current.getInventory(),
      ])
      setDiagnostic(diag)
      setInventory(inv)
      if (op.error) setActivationError(op.error)
    } catch (err) {
      const msg = errMsg(err)
      setActivationError(msg)
      toast.error(msg)
    } finally {
      setActivatingTarget(null)
    }
  }, [])

  const runWindowsActivation = useCallback(async () => {
    setActivatingTarget("windows")
    setActivationError(null)
    try {
      const op = await clientRef.current.activateWindows()
      setOperations((prev) => [op, ...prev.filter((o) => o.id !== op.id)])
      const [diag, inv] = await Promise.all([
        clientRef.current.getLatestDiagnostic(),
        clientRef.current.getInventory(),
      ])
      setDiagnostic(diag)
      setInventory(inv)
      if (op.error) setActivationError(op.error)
    } catch (err) {
      const msg = errMsg(err)
      setActivationError(msg)
      toast.error(msg)
    } finally {
      setActivatingTarget(null)
    }
  }, [])

  const cleanupDownloads = useCallback(async () => {
    setDownloadsError(null)
    setSettingsError(null)
    try {
      const summary = await clientRef.current.cleanupDownloadFiles()
      const refreshedJobs = await clientRef.current.listDownloads()
      setJobs(refreshedJobs)
      return summary
    } catch (err) {
      const msg = errMsg(err)
      setDownloadsError(msg)
      setSettingsError(msg)
      toast.error(msg)
      return null
    }
  }, [])

  const updatePreferences = useCallback(
    async (theme: string, language: Language) => {
      setSettingsError(null)
      setLanguage(language)
      try {
        const updated = await clientRef.current.setPreferences(theme, language)
        setPreferences(updated)
      } catch (err) {
        const msg = errMsg(err)
        setSettingsError(msg)
        toast.error(msg)
      }
    },
    [setLanguage],
  )

  const pickDownloadsFolder = useCallback(async () => {
    setSettingsError(null)
    try {
      const updated = await clientRef.current.chooseDownloadsFolder()
      if (updated) setPreferences(updated)
    } catch (err) {
      const msg = errMsg(err)
      setSettingsError(msg)
      toast.error(msg)
    }
  }, [])

  const resetDownloadsFolderPref = useCallback(async () => {
    setSettingsError(null)
    try {
      const updated = await clientRef.current.resetDownloadsFolder()
      setPreferences(updated)
    } catch (err) {
      const msg = errMsg(err)
      setSettingsError(msg)
      toast.error(msg)
    }
  }, [])

  const openAppsSettings = useCallback(async () => {
    try {
      await clientRef.current.openWindowsAppsSettings()
    } catch (err) {
      toast.error(errMsg(err))
    }
  }, [])

  const exportReport = useCallback(async (reportRef: string) => {
    setActivationError(null)
    try {
      return await clientRef.current.exportRedactedReport(reportRef)
    } catch (err) {
      const msg = errMsg(err)
      setActivationError(msg)
      toast.error(msg)
      return null
    }
  }, [])

  return (
    <AppStoreContext.Provider
      value={{
        client,
        loading,
        catalogView,
        jobs,
        inventory,
        operations,
        diagnostic,
        provenance,
        preferences,
        refreshingCatalog,
        runningDiagnostics,
        activatingTarget,
        catalogError,
        downloadsError,
        activationError,
        settingsError,
        refreshCatalogNow,
        startDownloadJob,
        saveDownloadSelectionJob,
        pauseDownloadJob,
        resumeDownloadJob,
        restartDownloadJob,
        cancelDownloadJob,
        checkConflict,
        checkSelectionConflict,
        installDownloadJob,
        runDiagnostics,
        runOfficeActivation,
        runWindowsActivation,
        cleanupDownloads,
        updatePreferences,
        pickDownloadsFolder,
        resetDownloadsFolderPref,
        openAppsSettings,
        exportReport,
      }}
    >
      {children}
    </AppStoreContext.Provider>
  )
}

export function useAppStore() {
  const ctx = useContext(AppStoreContext)
  if (!ctx) {
    throw new Error("useAppStore must be used inside AppStoreProvider")
  }
  return ctx
}
