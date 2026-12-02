// Janela de configurações: aparência, comportamento, índice (serviço) e sobre.
import { api, errorText, type ServiceConfig, type StatusResponse } from "./api";
import { applyTheme, prefs, savePrefs } from "./prefs";
import { el, fmtCount, modal, toast } from "./ui";

type Tab = "geral" | "indice" | "exclusoes" | "sobre";

function sw(checked: boolean, onChange: (v: boolean) => void): HTMLElement {
  const input = el("input", { type: "checkbox", checked });
  input.onchange = () => onChange(input.checked);
  return el("label", { class: "switch" }, input, el("span"));
}

function field(title: string, hint: string, control: HTMLElement): HTMLElement {
  return el("div", { class: "field" }, el("div", {}, el("span", {}, title), hint ? el("small", {}, hint) : ""), control);
}

function select<T extends string>(value: T, options: [T, string][], onChange: (v: T) => void): HTMLSelectElement {
  const s = el("select", {}, ...options.map(([v, l]) => el("option", { value: v, textContent: l, selected: v === value })));
  s.onchange = () => onChange(s.value as T);
  return s;
}

/** Converte uma tecla pressionada em acelerador do Tauri (ex.: Ctrl+Alt+Space). */
function accelerator(e: KeyboardEvent): string | null {
  const code = e.code;
  let key: string | null = null;
  if (/^Key[A-Z]$/.test(code)) key = code.slice(3);
  else if (/^Digit\d$/.test(code)) key = code.slice(5);
  else if (/^F\d{1,2}$/.test(code)) key = code;
  else if (code === "Space") key = "Space";
  else if (["Backquote", "Minus", "Equal", "Period", "Comma", "Slash", "Semicolon"].includes(code)) key = code;
  if (!key) return null;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean);
  if (!mods.length && !/^F\d/.test(key)) return null;
  return [...mods, key].join("+");
}

function editableList(items: string[], placeholder: string, onChange: (v: string[]) => void, pick?: () => Promise<string | null>): HTMLElement {
  const wrap = el("div");
  const draw = () => {
    const list = el("div", { class: "list" });
    if (!items.length) list.append(el("div", { class: "none" }, "Nenhum item"));
    items.forEach((it, i) => {
      const rm = el("button", { class: "btn small", textContent: "Remover" });
      rm.onclick = () => {
        items.splice(i, 1);
        onChange(items);
        draw();
      };
      list.append(el("div", { class: "li" }, el("span", { class: "grow", title: it }, it), rm));
    });
    const input = el("input", { type: "text", placeholder });
    const add = el("button", { class: "btn small primary", textContent: "Adicionar" });
    const push = (v: string) => {
      const t = v.trim();
      if (!t || items.includes(t)) return;
      items.push(t);
      onChange(items);
      draw();
    };
    add.onclick = () => push(input.value);
    input.onkeydown = (e) => {
      if (e.key === "Enter") push(input.value);
    };
    const row = el("div", { class: "add" }, input, add);
    if (pick) {
      const browse = el("button", { class: "btn small", textContent: "Procurar…" });
      browse.onclick = async () => {
        const f = await pick();
        if (f) push(f);
      };
      row.insertBefore(browse, add);
    }
    wrap.replaceChildren(list, row);
  };
  draw();
  return wrap;
}

export async function openSettings(onChanged: () => void, initial: Tab = "geral"): Promise<void> {
  let config: ServiceConfig | null = null;
  let status: StatusResponse | null = null;
  try {
    [config, status] = await Promise.all([api.getConfig(), api.status()]);
  } catch {
    /* serviço indisponível: só as abas locais funcionam */
  }
  const autostart = await api.getAutostart().catch(() => false);
  let dirty = false;
  const saveConfig = async () => {
    if (!config || !dirty) return;
    try {
      await api.setConfig(config);
      dirty = false;
      toast("Configuração do índice salva");
      onChanged();
    } catch (e) {
      toast(errorText(e), "error");
    }
  };
  const touch = () => {
    dirty = true;
    window.clearTimeout(saveTimer);
    saveTimer = window.setTimeout(saveConfig, 600);
  };
  let saveTimer = 0;

  modal(
    (close) => {
      const pane = el("div", { class: "pane" });
      const tabs: [Tab, string][] = [["geral", "Geral"], ["indice", "Índice"], ["exclusoes", "Exclusões"], ["sobre", "Sobre"]];
      const nav = el("nav", {}, el("h2", {}, "Configurações"));
      const buttons = tabs.map(([id, label]) => {
        const b = el("button", { textContent: label });
        b.onclick = () => show(id);
        nav.append(b);
        return [id, b] as const;
      });
      const done = el("button", { class: "btn primary", textContent: "Concluir" });
      done.onclick = close;
      nav.append(el("div", { class: "grow" }), done);

      const noService = () => el("p", { class: "hint" }, "O serviço de indexação não está disponível. Instale/inicie o serviço para alterar estas opções.");

      const show = (tab: Tab) => {
        buttons.forEach(([id, b]) => b.classList.toggle("on", id === tab));
        if (tab === "geral") {
          const hk = el("input", { type: "text", value: prefs.hotkey, readOnly: true, placeholder: "Pressione a combinação" });
          hk.onkeydown = async (e) => {
            e.preventDefault();
            if (e.key === "Backspace" || e.key === "Delete") {
              hk.value = "";
            } else {
              const acc = accelerator(e);
              if (!acc) return;
              hk.value = acc;
            }
            try {
              await api.setHotkey(hk.value);
              prefs.hotkey = hk.value;
              savePrefs();
              toast(hk.value ? `Atalho definido: ${hk.value}` : "Atalho removido");
            } catch (err) {
              toast(errorText(err), "error");
              hk.value = prefs.hotkey;
            }
          };
          pane.replaceChildren(
            el("h3", {}, "Geral"),
            field("Tema", "", select(prefs.theme, [["system", "Igual ao Windows"], ["dark", "Escuro"], ["light", "Claro"]], (v) => {
              prefs.theme = v;
              savePrefs();
              applyTheme();
            })),
            field("Densidade da lista", "", select(prefs.density, [["compact", "Compacta"], ["normal", "Normal"], ["comfortable", "Confortável"]], (v) => {
              prefs.density = v;
              savePrefs();
              applyTheme();
              onChanged();
            })),
            field("Coluna \"Criado\"", "Mostra a data de criação na lista", sw(prefs.showCreated, (v) => {
              prefs.showCreated = v;
              savePrefs();
              onChanged();
            })),
            field("Atalho global", "Mostra/oculta o BuscaUltra de qualquer lugar. Backspace remove.", hk),
            field("Iniciar com o Windows", "Abre minimizado na bandeja ao entrar", sw(autostart, async (v) => {
              try {
                await api.setAutostart(v);
              } catch (e) {
                toast(errorText(e), "error");
              }
            })),
            field("Fechar envia para a bandeja", "O X da janela apenas esconde o aplicativo", sw(prefs.closeToTray, (v) => {
              prefs.closeToTray = v;
              savePrefs();
            })),
            field("Esc esconde a janela", "Com a busca vazia, Esc oculta o BuscaUltra", sw(prefs.escHides, (v) => {
              prefs.escHides = v;
              savePrefs();
            })),
          );
        } else if (tab === "indice") {
          if (!config || !status) {
            pane.replaceChildren(el("h3", {}, "Índice"), noService());
            return;
          }
          const cfg = config;
          const table = el("table", { class: "vol-table" },
            el("thead", {}, el("tr", {}, ...["Unidade", "Sistema", "Método", "Estado", "Itens"].map((h) => el("th", {}, h)))),
            el("tbody", {}, ...status.volumes.map((v) => el("tr", {},
              el("td", { class: "data" }, `${v.root} ${v.label ? `(${v.label})` : ""}`),
              el("td", {}, v.filesystem || "—"),
              el("td", {}, v.method === "mft" ? "MFT + USN (tempo real)" : "Varredura + monitor"),
              el("td", {}, v.state === "ready" ? "Pronto" : v.state === "scanning" ? "Indexando…" : `Erro: ${v.error ?? ""}`),
              el("td", { class: "data" }, fmtCount(v.entries)),
            ))),
          );
          const drives = [...new Set([...status.volumes.map((v) => v.root).filter((r) => /^[A-Z]:$/.test(r)), ...cfg.excluded_drives])].sort();
          const driveToggles = drives.map((d) => field(`Indexar ${d}`, "", sw(!cfg.excluded_drives.includes(d), (v) => {
            cfg.excluded_drives = v ? cfg.excluded_drives.filter((x) => x !== d) : [...cfg.excluded_drives, d];
            touch();
          })));
          const rescan = el("button", { class: "btn small", textContent: "Reindexar tudo agora" });
          rescan.onclick = async () => {
            await api.rescan().catch((e) => toast(errorText(e), "error"));
            toast("Reindexação iniciada");
          };
          pane.replaceChildren(
            el("h3", {}, "Índice"),
            table,
            status.elevated ? "" : el("p", { class: "hint" }, "O serviço está sem privilégio de administrador: usando varredura (mais lenta). Reinstale o serviço para usar a MFT."),
            ...driveToggles,
            field("Unidades removíveis", "Pendrives e HDs externos", sw(cfg.include_removable, (v) => {
              cfg.include_removable = v;
              touch();
            })),
            el("div", { class: "section-title" }, "Pastas extras"),
            el("div", { class: "hint" }, "Pastas de rede ou fora das unidades indexadas (ex.: \\\\nas\\fotos)."),
            editableList(cfg.folders, "\\\\servidor\\compartilhamento", (v) => {
              cfg.folders = v;
              touch();
            }, api.pickFolder),
            el("div", { class: "field" }, el("div", {}, el("span", {}, "Reindexar"), el("small", {}, "Normalmente não é necessário: o índice se atualiza sozinho.")), rescan),
          );
        } else if (tab === "exclusoes") {
          if (!config) {
            pane.replaceChildren(el("h3", {}, "Exclusões"), noService());
            return;
          }
          const cfg = config;
          pane.replaceChildren(
            el("h3", {}, "Exclusões"),
            field("Ocultar arquivos ocultos", "Atributo H", sw(cfg.exclude_hidden, (v) => {
              cfg.exclude_hidden = v;
              touch();
            })),
            field("Ocultar arquivos de sistema", "Atributo S", sw(cfg.exclude_system, (v) => {
              cfg.exclude_system = v;
              touch();
            })),
            el("div", { class: "section-title" }, "Pastas ignoradas"),
            el("div", { class: "hint" }, "Tudo dentro delas some dos resultados. Aceita curingas: *\\node_modules, *\\.git, C:\\Windows\\WinSxS"),
            editableList(cfg.exclude_paths, "*\\node_modules", (v) => {
              cfg.exclude_paths = v;
              touch();
            }, api.pickFolder),
          );
        } else {
          pane.replaceChildren(
            el("h3", {}, "Sobre"),
            el("img", { class: "about-logo", src: "/logo.png", alt: "" }),
            el("p", {}, el("strong", {}, "BuscaUltra"), ` ${status ? `v${status.version}` : ""}`),
            el("p", { class: "hint" }, "Busca instantânea de arquivos para Windows. Lê a MFT do NTFS e acompanha o USN Journal em tempo real, como o Everything — com uma interface moderna."),
            el("p", { class: "hint" }, status ? `${fmtCount(status.total)} itens indexados em ${status.volumes.length} local(is).` : "Serviço indisponível."),
            el("p", { class: "hint" }, "Linha de comando: bu.exe <consulta>  (veja bu --help)"),
          );
        }
      };
      show(initial);
      return el("div", { class: "dialog settings", role: "dialog" }, nav, pane);
    },
    () => {
      window.clearTimeout(saveTimer);
      saveConfig();
    },
  );
}
