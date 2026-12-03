import { memo, useEffect, useMemo, useState } from "react"
import { Link, useLocation, useNavigate } from "react-router-dom"
import {
  ArrowClockwiseIcon,
  InfoIcon,
  PauseIcon,
  PlayIcon,
  TrashIcon,
  WarningCircleIcon,
  XIcon,
} from "@phosphor-icons/react"
import { toast } from "sonner"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty"
import { Progress } from "@/components/ui/progress"
import { ProductIcon } from "@/components/ProductStatusBadge"
import { InstallConflictNotice } from "@/components/InstallConflictNotice"
import { useI18n } from "@/app/i18n"
import { useAppStore } from "@/app/store"
import type { DownloadJob, InstallConflict } from "@/lib/contracts"
import {
  estimateEtaSeconds,
  formatBytes,
  formatDurationCompact,
  formatEditionLabel,
  formatProductTitle,
  resolveProductIcon,
} from "@/features/catalog/model"

const DownloadRow = memo(function DownloadRow({
  job,
  productTitle,
  productIcon,
  editionLabel,
  onPause,
  onResume,
  onRestart,
  onInstall,
  onCancel,
}: {
  job: DownloadJob
  productTitle: string
  productIcon: string
  editionLabel: string
  onPause: (id: string) => void
  onResume: (id: string) => void
  onRestart: (id: string) => void
  onInstall: (id: string) => void
  onCancel: (id: string, deleteFiles: boolean) => void
}) {
  const { t } = useI18n()

  const phaseLabel: Record<DownloadJob["phase"], string> = {
    queued: t("downloads.phaseQueued"),
    downloading: t("downloads.phaseDownloading"),
    paused: t("downloads.phasePaused"),
    restartRequired: t("downloads.phaseRestartRequired"),
    completed: t("downloads.phaseCompleted"),
    cancelled: t("downloads.phaseCancelled"),
    failed: t("downloads.phaseFailed"),
  }

  const pct =
    job.totalBytes !== null && job.totalBytes > 0
      ? Math.min(100, Math.floor((job.downloadedBytes / job.totalBytes) * 100))
      : null
  const etaSeconds =
    job.phase === "downloading"
      ? estimateEtaSeconds(job.downloadedBytes, job.totalBytes, job.bytesPerSec)
      : null
  const etaLabel = etaSeconds !== null ? formatDurationCompact(etaSeconds) : null

  return (
    <Card>
      <CardHeader>
        <div className="download-product">
          <ProductIcon name={productIcon} />
          <div>
            <CardTitle>
              <Link to={`/product/${job.productId}`}>{productTitle}</Link>
            </CardTitle>
            <CardDescription>
              {`${editionLabel}, ${job.variant.locale}, ${job.installArchitecture === "x64" ? "64 bits" : "32 bits"} (${job.fileName})`}
            </CardDescription>
          </div>
        </div>
        <CardAction>
          <Badge variant={job.phase === "failed" ? "destructive" : "secondary"}>
            {phaseLabel[job.phase]}
          </Badge>
        </CardAction>
      </CardHeader>
      <CardContent>
        {pct !== null ? (
          <Progress value={pct} aria-label={productTitle} />
        ) : (
          <Progress value={job.phase === "completed" ? 100 : undefined} aria-label={productTitle} />
        )}
        <div className="download-meta">
          <span>
            {pct !== null
              ? etaLabel
                ? `${pct}% · ${t("downloads.etaRemaining", { eta: etaLabel })}`
                : `${pct}%`
              : `${formatBytes(job.downloadedBytes)} (${t("downloads.unknownTotal")})`}
          </span>
          <span>
            {job.totalBytes !== null
              ? `${formatBytes(job.downloadedBytes)} / ${formatBytes(job.totalBytes)}`
              : formatBytes(job.downloadedBytes)}
            {job.bytesPerSec ? ` (${formatBytes(job.bytesPerSec)}/s)` : ""}
          </span>
        </div>
        {job.error && (
          <Alert variant="destructive" className="mt-3">
            <WarningCircleIcon />
            <AlertDescription>{job.error}</AlertDescription>
          </Alert>
        )}
      </CardContent>
      <CardFooter className="justify-between gap-2 flex-wrap">
        <div className="flex gap-2">
          {job.phase !== "completed" && job.phase !== "cancelled" && (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => onCancel(job.id, false)}
            >
              <XIcon data-icon="inline-start" />
              {t("downloads.cancelKeep")}
            </Button>
          )}
          <Button
            variant="ghost"
            size="sm"
            onClick={() => onCancel(job.id, true)}
          >
            <TrashIcon data-icon="inline-start" />
            {t("downloads.cancelDelete")}
          </Button>
        </div>
        <div className="flex gap-2">
          {(job.phase === "downloading" || job.phase === "queued") && (
            <Button variant="outline" size="sm" onClick={() => onPause(job.id)}>
              <PauseIcon data-icon="inline-start" />
              {t("downloads.pause")}
            </Button>
          )}
          {(job.phase === "paused" || job.phase === "failed") && (
            <Button variant="outline" size="sm" onClick={() => onResume(job.id)}>
              <PlayIcon data-icon="inline-start" />
              {t("downloads.resume")}
            </Button>
          )}
          {job.phase === "restartRequired" && (
            <Button variant="outline" size="sm" onClick={() => onRestart(job.id)}>
              <ArrowClockwiseIcon data-icon="inline-start" />
              {t("downloads.restart")}
            </Button>
          )}
          {job.phase === "completed" && (
            <Button size="sm" onClick={() => onInstall(job.id)}>
              <PlayIcon data-icon="inline-start" />
              {t("downloads.install")}
            </Button>
          )}
        </div>
      </CardFooter>
    </Card>
  )
})

export default function DownloadsPage() {
  const { t } = useI18n()
  const {
    catalogView,
    jobs,
    loading,
    downloadsError,
    pauseDownloadJob,
    resumeDownloadJob,
    restartDownloadJob,
    cancelDownloadJob,
    checkConflict,
    saveDownloadSelectionJob,
    installDownloadJob,
    cleanupDownloads,
    openAppsSettings,
  } = useAppStore()
  const [pendingConflict, setPendingConflict] = useState<{
    jobId: string
    conflict: InstallConflict
  } | null>(null)
  const [selectionJobId, setSelectionJobId] = useState<string | null>(null)
  const [selectedApps, setSelectedApps] = useState<string[]>([])
  const [savingSelection, setSavingSelection] = useState(false)

  const snapshot = catalogView?.snapshot
  const location = useLocation()
  const navigate = useNavigate()
  const routeState = location.state as { installJobId?: string } | null
  const visibleJobs = useMemo(
    () => jobs.filter((j) => j.phase !== "cancelled"),
    [jobs],
  )

  const openSelection = (jobId: string) => {
    const job = jobs.find((entry) => entry.id === jobId)
    const edition = job ? snapshot?.editions[job.editionId] : undefined
    if (!job || !edition || edition.included_apps.length === 0) {
      toast.error(t("downloads.selectionUnavailable"))
      return
    }
    setSelectedApps(job.selectedApps ?? edition.included_apps)
    setSelectionJobId(jobId)
  }

  useEffect(() => {
    if (!routeState?.installJobId || loading) return
    openSelection(routeState.installJobId)
    navigate(location.pathname, { replace: true, state: null })
  }, [jobs, loading, location.pathname, navigate, routeState?.installJobId, snapshot])

  const handleInstall = (jobId: string) => {
    openSelection(jobId)
  }

  const handleSelectionSubmit = async () => {
    if (!selectionJobId) return
    setSavingSelection(true)
    const saved = await saveDownloadSelectionJob(selectionJobId, selectedApps)
    setSavingSelection(false)
    if (!saved) return

    const jobId = selectionJobId
    setSelectionJobId(null)
    const conflict = await checkConflict(jobId)
    if (conflict) {
      setPendingConflict({ jobId, conflict })
      return
    }
    await installDownloadJob(jobId, false)
  }
  const selectionEdition = selectionJobId
    ? snapshot?.editions[jobs.find((job) => job.id === selectionJobId)?.editionId ?? ""]
    : undefined

  return (
    <div className="page">
      {selectionJobId && selectionEdition && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
          <section
            role="dialog"
            aria-modal="true"
            aria-labelledby="app-selection-title"
            className="max-h-[90vh] w-full max-w-xl overflow-y-auto rounded-xl border bg-background p-6 shadow-xl"
          >
            <h2 id="app-selection-title" className="text-lg font-semibold">
              {t("downloads.selectionTitle")}
            </h2>
            <p className="mt-2 text-sm text-muted-foreground">
              {t("downloads.selectionDescription", { edition: selectionEdition.sku })}
            </p>
            <div className="my-4 flex gap-2">
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={() => setSelectedApps(selectionEdition.included_apps)}
              >
                {t("downloads.selectAll")}
              </Button>
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={selectionEdition.included_apps.length === 1}
                onClick={() => setSelectedApps([])}
              >
                {t("downloads.deselectAll")}
              </Button>
            </div>
            <div className="max-h-72 space-y-2 overflow-y-auto">
              {selectionEdition.included_apps.map((app) => (
                <label key={app} className="flex items-center gap-3 rounded-md border p-3">
                  <input
                    type="checkbox"
                    checked={selectedApps.includes(app)}
                    disabled={selectionEdition.included_apps.length === 1}
                    onChange={(event) =>
                      setSelectedApps((current) =>
                        event.target.checked
                          ? [...current, app]
                          : current.filter((entry) => entry !== app),
                      )
                    }
                  />
                  <span>{app}</span>
                </label>
              ))}
            </div>
            {selectedApps.length === 0 && (
              <p className="mt-3 text-sm text-destructive">
                {t("downloads.selectionEmpty")}
              </p>
            )}
            <div className="mt-6 flex justify-end gap-2">
              <Button
                type="button"
                variant="outline"
                disabled={savingSelection}
                onClick={() => setSelectionJobId(null)}
              >
                {t("downloads.selectionCancel")}
              </Button>
              <Button
                type="button"
                disabled={savingSelection || selectedApps.length === 0}
                onClick={handleSelectionSubmit}
              >
                {savingSelection ? t("downloads.selectionSaving") : t("downloads.selectionContinue")}
              </Button>
            </div>
          </section>
        </div>
      )}
      <div className="intro">
        <div>
          <h1>{t("downloads.title")}</h1>
        </div>
        <div className="flex flex-wrap gap-2">
          {visibleJobs.length > 0 && (
            <Button variant="outline" onClick={cleanupDownloads}>
              <TrashIcon data-icon="inline-start" />
              {t("downloads.cleanupAll")}
            </Button>
          )}
          <Button variant="outline" asChild>
            <Link to="/catalog">{t("downloads.addProduct")}</Link>
          </Button>
        </div>
      </div>

      {downloadsError && (
        <Alert variant="destructive" className="mb-5">
          <WarningCircleIcon />
          <AlertTitle>{t("status.failed")}</AlertTitle>
          <AlertDescription>{downloadsError}</AlertDescription>
        </Alert>
      )}

      {pendingConflict && (
        <InstallConflictNotice conflict={pendingConflict.conflict}>
          <Button variant="outline" size="sm" onClick={openAppsSettings}>
            {t("detail.openWindowsApps")}
          </Button>
          <Button
            size="sm"
            onClick={async () => {
              const jobId = pendingConflict.jobId
              setPendingConflict(null)
              await installDownloadJob(jobId, true)
            }}
          >
            {t("detail.installAnyway")}
          </Button>
        </InstallConflictNotice>
      )}

      <div className="download-list">
        {visibleJobs.map((job) => {
          const prod = snapshot?.products[job.productId]
          const ed = snapshot?.editions[job.editionId]
          const title = prod ? formatProductTitle(prod) : job.productId
          const icon = prod ? resolveProductIcon(prod.family) : "office"
          const edLabel = ed
            ? formatEditionLabel(ed.sku, ed.channel)
            : job.editionId
          return (
            <DownloadRow
              key={job.id}
              job={job}
              productTitle={title}
              productIcon={icon}
              editionLabel={edLabel}
              onPause={pauseDownloadJob}
              onResume={resumeDownloadJob}
              onRestart={restartDownloadJob}
              onInstall={handleInstall}
              onCancel={cancelDownloadJob}
            />
          )
        })}
      </div>

      {visibleJobs.length === 0 && (
        <Empty>
          <EmptyHeader>
            <EmptyTitle>{t("downloads.emptyTitle")}</EmptyTitle>
            <EmptyDescription>{t("downloads.emptyDescription")}</EmptyDescription>
          </EmptyHeader>
        </Empty>
      )}

      <p className="quiet-note">
        <InfoIcon aria-hidden="true" />
        <span>{t("downloads.openFolderNote")}</span>
      </p>
    </div>
  )
}
