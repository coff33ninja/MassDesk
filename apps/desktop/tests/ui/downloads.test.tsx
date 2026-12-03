import { render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { describe, expect, it, vi } from "vitest"
import { AppRoot } from "@/App"
import { createMockClient, makeCatalogView } from "./mock-client"
import type { Change, DownloadJob, Operation } from "@/lib/contracts"

describe("Downloads page contracts", () => {
  it("uses the selected edition's catalog apps and saves the subset before installation", async () => {
    const user = userEvent.setup()
    const view = makeCatalogView()
    view.snapshot!.products["office-2021"] = {
      id: "office-2021",
      family: "Office",
      generation: "2021",
    }
    view.snapshot!.editions["office-2021-proplus"] = {
      id: "office-2021-proplus",
      product_id: "office-2021",
      sku: "ProPlus2021Retail",
      channel: "retail",
      included_apps: ["Word", "Excel"],
      locales: ["en-us"],
    }
    const base = await createMockClient().startDownload("v-online-en-x64", "x64")
    const job = {
      ...base,
      productId: "office-2021",
      editionId: "office-2021-proplus",
      phase: "completed" as const,
      selectedApps: null,
    }
    const operation: Operation = {
      id: "install-1",
      kind: "install",
      jobId: job.id,
      editionId: job.editionId,
      installArchitecture: job.installArchitecture,
      processOutcome: "pending",
      exitCode: null,
      installationConfirmed: false,
      awaitingInventory: true,
      mountImagePath: null,
      mountLetter: null,
      error: null,
      startedAt: 100,
      completedAt: null,
    }
    const client = createMockClient({
      getCatalog: vi.fn(async () => view),
      listDownloads: vi.fn(async () => [job]),
      installJob: vi.fn(async () => operation),
    })

    render(<AppRoot client={client} initialRoute="/downloads" />)
    await user.click(await screen.findByRole("button", { name: "Instalar", exact: true }))

    expect(await screen.findByText(/ProPlus2021Retail/)).toBeInTheDocument()
    expect(screen.getAllByRole("checkbox")).toHaveLength(2)
    expect(screen.getByRole("checkbox", { name: "Word" })).toBeChecked()
    expect(screen.getByRole("checkbox", { name: "Excel" })).toBeChecked()

    await user.click(screen.getByRole("checkbox", { name: "Excel" }))
    await user.click(screen.getByRole("button", { name: "Continuar para instalar" }))

    await waitFor(() => {
      expect(client.saveDownloadSelection).toHaveBeenCalledWith(job.id, ["Word"])
    })
    expect(client.installJob).toHaveBeenCalledWith(job.id, false)
  })

  it("shows known progress percentage vs unknown total bytes and persists errors after failed start", async () => {
    const user = userEvent.setup()
    let emitJob: ((c: Change<DownloadJob>) => void) | undefined
    const jobA: DownloadJob = {
      id: "dl-known",
      variantId: "v-online-pt-x64",
      productId: "office-2024",
      editionId: "office-2024-proplus",
      installArchitecture: "x64",
      variant: {
        id: "v-online-pt-x64",
        edition_id: "office-2024-proplus",
        locale: "pt-pt",
        architecture: "x64",
        media: "online",
        url: "https://c2rsetup.officeapps.live.com/c2r/download.aspx",
        source_sha256: "a".repeat(64),
      },
      catalogRevision: {
        url: "https://massgrave.dev/office_c2r_links",
        fetched_at_unix: 100,
        sha256: "a".repeat(64),
      },
      jobDir: "job-dl-known",
      fileName: "OfficeSetup.exe",
      selectedApps: null,
      phase: "downloading",
      downloadedBytes: 524_288,
      totalBytes: 1_048_576,
      bytesPerSec: 120_000,
      etag: null,
      lastModified: null,
      error: null,
      createdAt: 100,
      updatedAt: 100,
    }
    const jobUnknown: DownloadJob = {
      ...jobA,
      id: "dl-unknown",
      variantId: "v-visio-pt-x64",
      productId: "visio-2024",
      editionId: "visio-2024-pro",
      downloadedBytes: 2_097_152,
      totalBytes: null,
      phase: "paused",
    }

    const client = createMockClient({
      listDownloads: vi.fn(async () => [jobA, jobUnknown]),
      pauseDownload: vi.fn(async () => {
        throw new Error("Disco sem permissão de escrita")
      }),
      onJobChanged: vi.fn(async (cb) => {
        emitJob = cb
        return () => {}
      }),
    })

    render(<AppRoot client={client} initialRoute="/downloads" />)

    await waitFor(() => {
      expect(screen.getByText(/50% · ~5s restantes/)).toBeInTheDocument()
    })
    // Unknown total bytes must not invent a percentage.
    expect(screen.getByText(/Tamanho total desconhecido/)).toBeInTheDocument()
    expect(screen.getAllByText(/2\.0 MB/).length).toBeGreaterThanOrEqual(1)

    // Live row update via event
    emitJob?.({
      revision: 1,
      timestamp: 200,
      data: { ...jobA, downloadedBytes: 786_432 },
    })
    await waitFor(() => {
      expect(screen.getByText(/75% · ~3s restantes/)).toBeInTheDocument()
    })

    // Error persists inline inside Alert on page
    await user.click(screen.getByRole("button", { name: /Pausar/i }))
    await waitFor(() => {
      const alert = screen.getByRole("alert")
      expect(within(alert).getByText(/Disco sem permissão de escrita/)).toBeInTheDocument()
    })
    expect(screen.queryByText(/Gere os ficheiros obtidos e inicia a instalação/i)).not.toBeInTheDocument()

    // Footer shows paused when only paused job remains, then completed without dot
    emitJob?.({
      revision: 2,
      timestamp: 250,
      data: { ...jobA, phase: "paused" },
    })
    await waitFor(() => {
      expect(screen.getByRole("link", { name: /2 transferências em pausa/i })).toBeInTheDocument()
    })

    emitJob?.({
      revision: 3,
      timestamp: 300,
      data: { ...jobA, phase: "completed", downloadedBytes: 1_048_576 },
    })
    emitJob?.({
      revision: 4,
      timestamp: 301,
      data: { ...jobUnknown, phase: "cancelled" },
    })
    await waitFor(() => {
      expect(screen.getByRole("link", { name: /1 transferência concluída/i })).toBeInTheDocument()
    })
    expect(document.querySelector(".footer-status-dot")).toBeNull()
  })
})
