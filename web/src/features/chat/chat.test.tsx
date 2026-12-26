import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expectAccessible, ready, renderApp } from "../../test/render";

const composer = () => screen.getByRole("textbox", { name: "Mensagem" });
const userClick = (el: Element) => act(async () => void fireEvent.click(el));
const lastReply = () => screen.getAllByRole("article").at(-1) as HTMLElement;

async function send(user: ReturnType<typeof renderApp>["user"], text: string) {
  await waitFor(() => expect(composer().hasAttribute("disabled")).toBe(false));
  await user.click(composer());
  await user.type(composer(), `${text}{Enter}`);
}

describe("first opening", () => {
  it("A: nothing configured shows two paths and no chat list", async () => {
    renderApp({ scenario: "empty" });
    await ready();
    expect(await screen.findByRole("heading", { level: 1, name: "Conecte um modelo para começar" })).toBeTruthy();
    expect(await screen.findByText(/Nenhum servidor local encontrado/)).toBeTruthy();
    expect(screen.queryByRole("navigation", { name: "Conversas" })).toBeNull();
    expect(screen.getByRole("link", { name: /Baixar o Ollama/ }).textContent).toContain("(abre no navegador)");
    await expectAccessible();
  });

  it("A with a local server without models says how to get one", async () => {
    renderApp({ scenario: "local_no_models" });
    await ready();
    expect(await screen.findByText("Carregue um modelo no LM Studio e procure de novo.")).toBeTruthy();
  });

  it("B: only a local server opens a new chat with its model and a dismissable notice", async () => {
    const { user } = renderApp({ scenario: "local" });
    await ready();
    expect(await screen.findByText("Encontramos o Ollama neste computador com 3 modelos. Conversas com modelos locais não têm custo.")).toBeTruthy();
    expect(screen.getByText(/Modelo: llama3.2:3b/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Fechar aviso" }));
    expect(screen.queryByText(/Encontramos o Ollama/)).toBeNull();
  });

  it("external links go through app.open_external, never the webview", async () => {
    const { user, mock } = renderApp({ scenario: "empty" });
    await ready();
    await user.click(await screen.findByRole("link", { name: /Baixar o Ollama/ }));
    expect(mock.opened).toEqual(["https://ollama.com/download"]);
    expect(location.hash).toBe("#/chat");
    screen.getByRole("link", { name: /Baixar o LM Studio/ }).focus();
    await user.keyboard("{Enter}");
    expect(mock.opened).toEqual(["https://ollama.com/download", "https://lmstudio.ai/"]);
  });
});

describe("first opening, unconfirmed local server", () => {
  it("shows a detected server as found, with the confirmation, then opens a chat with it", async () => {
    const { user } = renderApp({ scenario: "local_detected" });
    await ready();
    expect(await screen.findByText("Encontramos o Ollama em 127.0.0.1:11434, mas não deu para confirmar que ele é seu. Confirme para usar.")).toBeTruthy();
    expect(screen.queryByText(/Nenhum servidor local encontrado/)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Confirmar e usar" }));
    expect(await screen.findByText(/Encontramos o Ollama neste computador com 3 modelos/)).toBeTruthy();
  });

  it("confirming a server without models says how to pull one", async () => {
    const { user } = renderApp({ scenario: "local_detected", ollamaModels: [] });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Confirmar e usar" }));
    expect(await screen.findByText(/ollama pull/)).toBeTruthy();
    expect(screen.queryByText(/não está respondendo/)).toBeNull();
  });
});

describe("first opening, configured", () => {
  it("C: providers but no chats shows the empty list and a new chat", async () => {
    renderApp({ seedThreads: false });
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Conversas" });
    expect(await within(nav).findByText("Suas conversas aparecem aqui.")).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2, name: "Assistente" })).toBeTruthy();
    expect(screen.getByText("Comece uma conversa com Assistente.")).toBeTruthy();
  });
});

afterEach(() => {
  vi.useRealTimers();
});

describe("conversation", () => {
  it("streams a reply to the end: model header, footer with tokens and cost, one 'Resposta pronta'", async () => {
    const { user } = renderApp();
    await ready();
    await screen.findByText(/Modelo: Claude Sonnet 4.5/);
    await send(user, "Revise o plano");
    await waitFor(() => expect(location.hash).toMatch(/^#\/chat\/thr_/));
    expect(await screen.findByRole("button", { name: "Parar geração" })).toBeTruthy();
    await waitFor(() => expect(screen.getByTestId("chat-status").textContent).toBe("Resposta pronta."), { timeout: 5000 });
    const reply = lastReply();
    expect(within(reply).getByRole("heading", { level: 3 }).textContent).toMatch(/^Assistente · Claude Sonnet 4.5, /);
    expect(within(reply).getByText(/raciocínio médio/)).toBeTruthy();
    expect(within(reply).getByText(/\d+ entrada · \d+ saída · US\$ /)).toBeTruthy();
    expect(reply.getAttribute("aria-busy")).toBeNull();
    expect(screen.getByRole("button", { name: "Enviar mensagem" })).toBeTruthy();
    expect(document.activeElement).toBe(composer());
  });

  it("Esc stops the reply: partial text stays with 'Parada por você'", async () => {
    const { user } = renderApp({ batchMs: [20, 30] });
    await ready();
    await send(user, "Uma resposta longa");
    await waitFor(() => expect(lastReply().querySelector(".md")?.textContent?.length).toBeGreaterThan(5), { timeout: 3000 });
    await user.keyboard("{Escape}");
    expect(await screen.findByText("Parada por você")).toBeTruthy();
    expect(screen.getByText("Tokens não informados pelo provedor")).toBeTruthy();
    await waitFor(() => expect(screen.getByTestId("chat-status").textContent).toBe("Geração parada."));
  });

  it("an error mid-stream keeps the text, alerts and offers retry, which answers below", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "Explique #fail-mid");
    const alert = await screen.findByRole("alert", {}, { timeout: 5000 });
    expect(alert.textContent).toContain("A conexão caiu no meio da resposta. O texto recebido até aqui foi mantido.");
    expect(screen.getByText("Resposta incompleta")).toBeTruthy();
    await user.click(within(alert).getByRole("button", { name: "Tentar de novo" }));
    await waitFor(() => expect(screen.getAllByRole("article")).toHaveLength(4));
  });

  it("an API error before the first delta offers the local model", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "Oi #fail-early");
    const alert = await screen.findByRole("alert", {}, { timeout: 5000 });
    expect(alert.textContent).toContain("Não foi possível falar com api.anthropic.com.");
    expect(within(alert).getByRole("button", { name: "Usar llama3.2:3b" })).toBeTruthy();
  });

  it("a refused key sends to Providers instead of retrying", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "Oi #bad-key");
    const alert = await screen.findByRole("alert", {}, { timeout: 5000 });
    expect(within(alert).queryByRole("button", { name: "Tentar de novo" })).toBeNull();
    await user.click(within(alert).getByRole("button", { name: "Ir para Provedores" }));
    expect(location.hash).toBe("#/providers/prv_anthropic");
  });

  it("switching model mid-chat: hint, divider, and each reply names the model that answered", async () => {
    const { user } = renderApp({ route: "/chat" });
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Conversas" });
    await user.click(within(nav).getByRole("link", { name: /Script de backup/ }));
    await screen.findByText(/Assistente · Claude Haiku 4.5/);
    // Haiku declares no reasoning levels: the control is hidden.
    expect(screen.queryByRole("button", { name: /Raciocínio:/ })).toBeNull();
    await user.keyboard("{Control>}{Shift>}m{/Shift}{/Control}");
    const search = await screen.findByPlaceholderText("Buscar modelo…");
    await user.type(search, "llama");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.getByTestId("chat-status").textContent).toBe("Vale a partir da próxima mensagem."));
    await send(user, "Resuma");
    expect(await screen.findByRole("separator", { name: "" })).toBeTruthy();
    expect(screen.getByText("Modelo trocado para llama3.2:3b")).toBeTruthy();
    const headings = screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent);
    expect(headings.filter((h) => h?.startsWith("Assistente · Claude Haiku 4.5"))).toHaveLength(1);
    await waitFor(() => expect(screen.getAllByRole("heading", { level: 3 }).at(-1)?.textContent).toMatch(/^Assistente · llama3.2:3b \(Ollama\)/));
  });

  it("says it is still waiting after 30 s without a delta, once", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true, toFake: ["setTimeout", "clearTimeout", "Date"] });
    const { user } = renderApp({ slowMs: 120_000 });
    await ready();
    await send(user, "Oi #slow");
    expect(await screen.findByText("Pensando…")).toBeTruthy();
    expect(screen.queryByText("Ainda esperando a Anthropic.")).toBeNull();
    await act(() => vi.advanceTimersByTimeAsync(31_000));
    // Shown in the reply and announced once in the status region.
    expect((await screen.findAllByText("Ainda esperando a Anthropic.")).length).toBe(2);
    await waitFor(() => expect(screen.getByTestId("chat-status").textContent).toBe("Ainda esperando a Anthropic."));
  });

  it("follows the reply at the end and stops following once the user scrolls up", async () => {
    const observers: ResizeObserverCallback[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: ResizeObserverCallback) {
          observers.push(cb);
        }
        observe() {}
        disconnect() {}
        unobserve() {}
      },
    );
    renderApp();
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Conversas" });
    await userClick(within(nav).getByRole("link", { name: /Revisar contrato/ }));
    await screen.findByText("Modelo trocado para llama3.2:3b");
    const box = screen.getByTestId("chat-scroll");
    Object.defineProperty(box, "scrollHeight", { configurable: true, value: 2000 });
    Object.defineProperty(box, "clientHeight", { configurable: true, value: 400 });
    const grow = () => act(() => observers.forEach((cb) => cb([], {} as ResizeObserver)));
    box.scrollTop = 1580; // within 48 px of the end
    fireEvent.scroll(box);
    await grow();
    expect(box.scrollTop).toBe(2000);
    box.scrollTop = 200;
    fireEvent.scroll(box);
    await grow();
    expect(box.scrollTop).toBe(200);
    expect(await screen.findByRole("button", { name: "Ir ao fim" })).toBeTruthy();
    vi.unstubAllGlobals();
  });

  it("switching chats mid-stream: the other chat is idle and the reply is complete on return", async () => {
    const { user } = renderApp({ batchMs: [15, 25] });
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Conversas" });
    await user.click(within(nav).getByRole("link", { name: /Plano de testes/ }));
    await screen.findByText(/Assistente · Claude Sonnet 4.5/);
    await send(user, "Continue");
    await waitFor(() => expect(within(nav).getByRole("link", { name: /Plano de testes.*gerando resposta/ })).toBeTruthy());
    await user.click(within(nav).getByRole("link", { name: /Script de backup/ }));
    expect(await screen.findByRole("button", { name: "Enviar mensagem" })).toBeTruthy();
    await waitFor(() => expect(within(nav).queryByText("gerando resposta")).toBeNull(), { timeout: 6000 });
    await user.click(within(nav).getByRole("link", { name: /Plano de testes/ }));
    await waitFor(() => expect(screen.getAllByRole("article")).toHaveLength(4));
    expect(lastReply().textContent).toContain("Mais detalhes em");
    expect(within(lastReply()).getByText(/\d+ entrada · \d+ saída/)).toBeTruthy();
  });

  it("a second Enter while chat.send is in flight is dropped", async () => {
    const { user, mock } = renderApp({ callMs: 80 });
    await ready();
    await waitFor(() => expect(composer().hasAttribute("disabled")).toBe(false));
    await user.type(composer(), "Uma vez");
    fireEvent.keyDown(composer(), { key: "Enter" });
    fireEvent.change(composer(), { target: { value: "Duas vezes" } });
    fireEvent.keyDown(composer(), { key: "Enter" });
    await waitFor(() => expect(mock.calls.filter((c) => c.method === "chat.send")).toHaveLength(1));
    await new Promise((r) => setTimeout(r, 200));
    expect(mock.calls.filter((c) => c.method === "chat.send")).toHaveLength(1);
  });

  it("a known key typed in the chat shows as [REDACTED], as the core saved it", async () => {
    const { user } = renderApp({ route: "/providers" });
    await ready();
    const key = "sk-ant-api03-PASTED-IN-CHAT-k9k9";
    await user.click(await screen.findByRole("button", { name: "Adicionar provedor" }));
    const dialog = await screen.findByRole("dialog", { name: "Adicionar provedor" });
    await user.type(within(dialog).getByLabelText("API key"), key);
    await user.click(within(dialog).getByRole("button", { name: "Testar e salvar" }));
    await user.click(await screen.findByRole("button", { name: "Começar conversa" }));
    await send(user, `minha chave é ${key}`);
    // In the message (and in the thread title the core derived from it), never the key.
    await waitFor(() => expect(screen.getAllByRole("article").some((a) => a.textContent?.includes("minha chave é [REDACTED]"))).toBe(true));
    expect(document.documentElement.outerHTML.includes(key)).toBe(false);
  });

  it("a stopped local server fails the turn with its host", async () => {
    const { user, mock } = renderApp();
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Conversas" });
    await user.click(within(nav).getByRole("link", { name: /Revisar contrato/ }));
    await screen.findByText("Modelo trocado para llama3.2:3b");
    mock.setLocalRunning("ollama", false);
    await send(user, "Oi");
    const alert = await screen.findByRole("alert", {}, { timeout: 5000 });
    expect(alert.textContent).toContain("O Ollama não está respondendo em 127.0.0.1:11434.");
  });

  it("a turn the app closed in the middle of says so", async () => {
    const { user } = renderApp();
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Conversas" });
    await user.click(within(nav).getByRole("link", { name: /Ideias de nome/ }));
    expect((await screen.findByRole("alert")).textContent).toContain("A resposta parou porque o app fechou antes de ela terminar.");
  });

  it("reasoning level picker lists the catalog levels", async () => {
    const { user } = renderApp();
    await ready();
    await user.click(await screen.findByRole("button", { name: "Raciocínio: médio" }));
    const items = await screen.findAllByRole("menuitemradio");
    expect(items.map((i) => i.textContent)).toEqual(["desligado", "baixo", "médio", "alto"]);
  });

  it("Enter during IME composition does not send; Shift+Enter breaks the line", async () => {
    const { user, mock } = renderApp();
    await ready();
    await waitFor(() => expect(composer().hasAttribute("disabled")).toBe(false));
    await user.type(composer(), "linha 1{Shift>}{Enter}{/Shift}linha 2");
    expect((composer() as HTMLTextAreaElement).value).toBe("linha 1\nlinha 2");
    fireEvent.keyDown(composer(), { key: "Enter", isComposing: true });
    expect(mock.calls.some((c) => c.method === "chat.send")).toBe(false);
  });

  it("a removed provider leaves its chats asking for another model", async () => {
    const { user } = renderApp({ route: "/providers/prv_anthropic" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Mais ações" }));
    await user.click(await screen.findByRole("menuitem", { name: "Remover provedor" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Remover" }));
    await screen.findByText("Anthropic pessoal foi removido.");
    await user.click(screen.getByRole("link", { name: "Conversas" }));
    await user.click(await within(await screen.findByRole("navigation", { name: "Conversas" })).findByRole("link", { name: /Script de backup/ }));
    expect(await screen.findByText("claude-haiku-4-5 não está disponível agora: o provedor foi removido.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Enviar mensagem" }).hasAttribute("disabled")).toBe(true);
  });

  it("a seq gap stops applying deltas and reloads the reply when the turn ends", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "Explique #gap");
    expect(await screen.findByText("Recebendo…", {}, { timeout: 5000 })).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("Recebendo…")).toBeNull(), { timeout: 5000 });
    expect(lastReply().textContent).toContain("Mais detalhes em");
  });

  it("thread list: folds by bot, rename with F2 and delete with confirmation", async () => {
    const { user } = renderApp();
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Conversas" });
    const bot = within(nav).getByRole("button", { name: "Assistente", expanded: true });
    await user.click(bot);
    expect(within(nav).queryByRole("link", { name: /Script de backup/ })).toBeNull();
    expect(within(nav).getByRole("link", { name: /Limpar temporários do site/ })).toBeTruthy(); // Revisora's
    await user.click(bot);
    const item = within(nav).getByRole("link", { name: /Script de backup/ });
    item.focus();
    await user.keyboard("{F2}");
    const input = within(nav).getByRole("textbox", { name: "Novo título" });
    await user.clear(input);
    await user.type(input, "Backup diário{Enter}");
    expect(await within(nav).findByRole("link", { name: /Backup diário/ })).toBeTruthy();
    within(nav).getByRole("link", { name: /Backup diário/ }).focus();
    await user.keyboard("{Delete}");
    const confirm = await screen.findByRole("alertdialog", { name: "Excluir “Backup diário”?" });
    await user.click(within(confirm).getByRole("button", { name: "Excluir" }));
    await waitFor(() => expect(within(nav).queryByRole("link", { name: /Backup diário/ })).toBeNull());
  });

  it("a chat with replies passes axe", async () => {
    const { user } = renderApp();
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Conversas" });
    await user.click(within(nav).getByRole("link", { name: /Revisar contrato/ }));
    await screen.findByText("Modelo trocado para llama3.2:3b");
    await expectAccessible();
  });
});
