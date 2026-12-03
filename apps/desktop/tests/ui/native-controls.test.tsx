import { act, fireEvent, render, screen, waitFor } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { describe, expect, it, vi } from "vitest"
import { AppRoot } from "@/App"
import { createMockClient } from "./mock-client"
import { installedProduct, makeMultiVersionCatalog } from "./catalog-fixtures"
import type { Change, Inventory } from "@/lib/contracts"

describe("Desktop controls", () => {
  it("opens Downloads when starting a download from a product", async () => {
    const user = userEvent.setup()
    const client = createMockClient()
    render(<AppRoot client={client} initialRoute="/product/office-2024" />)
    await user.click(await screen.findByRole("button", { name: "Descarregar", exact: true }, { timeout: 5000 }))
    expect(await screen.findByRole("heading", { name: "Transferências", exact: true })).toBeInTheDocument()
    expect(client.startDownload).toHaveBeenCalledWith("v-online-pt-x64", "x64")
  })

  it("shows app selection before installation and keeps installation errors visible", async () => {
    const user = userEvent.setup()
    const job = await createMockClient().startDownload("v-online-pt-x64", "x64")
    const client = createMockClient({
      listDownloads: vi.fn(async () => [{ ...job, phase: "completed" as const }]),
      installJob: vi.fn(async () => { throw new Error("Falha ao iniciar a instalação") }),
    })
    render(<AppRoot client={client} initialRoute="/product/office-2024" />)
    await user.click(await screen.findByRole("button", { name: "Instalar", exact: true }, { timeout: 5000 }))
    expect(await screen.findByRole("heading", { name: "Transferências", exact: true })).toBeInTheDocument()
    expect(await screen.findByRole("heading", { name: "Escolher aplicações do Office" })).toBeInTheDocument()
    await user.click(screen.getByRole("button", { name: "Continuar para instalar" }))
    expect(client.installJob).toHaveBeenCalledWith(job.id, false)
    expect(await screen.findByRole("alert")).toHaveTextContent("Falha ao iniciar a instalação")
  })

  it("starts advanced options closed with no repeated selection or installer label", async () => {
    render(<AppRoot client={createMockClient()} initialRoute="/product/office-2024" />)
    const trigger = await screen.findByRole("button", { name: /Opções avançadas/ }, { timeout: 5000 })
    expect(trigger).toHaveAccessibleName("Opções avançadas")
    expect(trigger).toHaveAttribute("aria-expanded", "false")
    expect(screen.queryByText("Tipo de ficheiro")).not.toBeInTheDocument()
    expect(screen.queryByText("Instalador Microsoft")).not.toBeInTheDocument()
  })

  it("rechecks compatibility when the installed products change", async () => {
    let updateInventory: ((event: Change<Inventory>) => void) | undefined
    let installed = true
    const client = createMockClient({
      checkSelectionConflict: vi.fn(async () => installed ? { reason: "edition", installedSkus: ["O365ProPlusRetail"], installedArchitecture: "x64" as const } : null),
      onInventoryChanged: vi.fn(async (handler: (event: Change<Inventory>) => void) => {
        updateInventory = handler
        return () => {}
      }),
    })
    render(<AppRoot client={client} initialRoute="/product/office-2024" />)
    await screen.findByRole("alert", {}, { timeout: 5000 })
    expect(screen.getByRole("button", { name: "Descarregar", exact: true })).toBeDisabled()
    installed = false
    act(() => updateInventory!({ revision: 1, timestamp: 100, data: { observedAt: 100, products: [], windows: null } }))
    await waitFor(() => expect(screen.getByRole("button", { name: "Descarregar", exact: true })).toBeEnabled())
    expect(screen.queryByRole("alert")).not.toBeInTheDocument()
  })

  it("explains conflicts in the app language before downloading", async () => {
    const client = createMockClient({
      getPreferences: vi.fn(async () => ({ theme: "dark", language: "en", downloadsDir: "C:\\Downloads", customDownloadsOverride: false })),
      checkSelectionConflict: vi.fn(async () => ({ reason: "edition", installedSkus: ["O365ProPlusRetail"], installedArchitecture: "x64" as const })),
    })
    render(<AppRoot client={client} initialLanguage="en" initialRoute="/product/office-2024" />)
    const alert = await screen.findByRole("alert", {}, { timeout: 5000 })
    expect(alert).toHaveTextContent("Another Office edition is already installed")
    expect(alert).not.toHaveTextContent("Já existe")
    expect(client.checkSelectionConflict).toHaveBeenCalledWith("office-2024-proplus", "x64")
    expect(screen.getByRole("button", { name: "Download", exact: true })).toBeDisabled()
    expect(client.startDownload).not.toHaveBeenCalled()
  })

  it("defaults to the installed Office architecture when available", async () => {
    const view = makeMultiVersionCatalog()
    view.snapshot!.variants["online-x86"] = { ...view.snapshot!.variants["v-online-pt-x64"]!, id: "online-x86", architecture: "x86" }
    const client = createMockClient({
      getCatalog: vi.fn(async () => view),
      getInventory: vi.fn(async () => ({ observedAt: 100, products: [installedProduct("visio-2024", { sku: "VisioPro2024Retail", architecture: "x86" })], windows: null })),
      checkSelectionConflict: vi.fn(async () => null),
    })
    render(<AppRoot client={client} initialRoute="/product/office-2024" />)
    await waitFor(() => expect(client.checkSelectionConflict).toHaveBeenCalledWith("office-2024-proplus", "x86"))
    fireEvent.click(await screen.findByRole("button", { name: "Opções avançadas", exact: true }))
    expect(screen.getByRole("radio", { name: /32 bits/ })).toBeChecked()
  })

  it("keeps internal links clickable without native URL dragging", async () => {
    render(<AppRoot client={createMockClient()} initialRoute="/catalog" />)
    const link = await screen.findByRole("link", { name: "Catálogo", exact: true })
    expect(fireEvent.dragStart(link)).toBe(false)
  })

  it("shows a single edition and language as text", async () => {
    render(<AppRoot client={createMockClient()} initialRoute="/product/visio-2024" />)
    fireEvent.click(await screen.findByRole("button", { name: /Opções avançadas/ }, { timeout: 5000 }))
    expect(screen.queryByRole("combobox", { name: "Edição" })).not.toBeInTheDocument()
    expect(screen.queryByRole("combobox", { name: "Idioma" })).not.toBeInTheDocument()
    expect(screen.queryByRole("radio")).not.toBeInTheDocument()
    expect(screen.getByText("Instalador online (.exe)")).toBeInTheDocument()
    expect(screen.getAllByText("Visio Professional").length).toBeGreaterThan(0)
    expect(screen.getByText("Portuguese (Portugal)")).toBeInTheDocument()
  })
})
