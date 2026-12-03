// Tipos e chamadas ao backend Rust (comandos Tauri).
import { invoke } from "@tauri-apps/api/core";

export type SortField = "name" | "path" | "size" | "extension" | "modified" | "created";

export interface SearchOptions {
  match_case: boolean;
  whole_word: boolean;
  match_path: boolean;
  regex: boolean;
}

export interface SearchParams {
  query: string;
  filter_query?: string;
  options: SearchOptions;
  sort: SortField;
  descending: boolean;
  offset: number;
  count: number;
  snapshot?: string;
}

export interface Row {
  name: string;
  path: string;
  size: number;
  modified: number;
  created: number;
  attrs: number;
  is_dir: boolean;
}

export interface SearchResponse {
  total: number;
  offset: number;
  rows: Row[];
  highlights: string[];
  elapsed_ms: number;
  generation: number;
  snapshot: string;
}

export interface VolumeStatus {
  root: string;
  label: string;
  filesystem: string;
  method: "mft" | "walk";
  state: "scanning" | "ready" | "error";
  entries: number;
  scan_ms: number;
  error: string | null;
}

export interface AgentInfo {
  id: string;
  name: string;
  detected: boolean;
  installed: boolean;
  config_path: string;
}

export interface StatusResponse {
  version: string;
  total: number;
  generation: number;
  volumes: VolumeStatus[];
  elevated: boolean;
  can_manage_index: boolean;
  /** Índice de conteúdo; ausente quando desativado. */
  content?: ContentStatus | null;
}

export interface ContentStatus {
  indexed: number;
  pending: number;
  bytes_on_disk: number;
  /** Tudo indexado: busca por conteúdo sem filtro é completa. */
  ready: boolean;
}

export interface ServiceConfig {
  excluded_drives: string[];
  include_removable: boolean;
  folders: string[];
  exclude_paths: string[];
  exclude_hidden: boolean;
  exclude_system: boolean;
}

export type FileAction = "open" | "open_with" | "reveal" | "terminal" | "admin" | "properties";

export const api = {
  takeInitialQuery: () => invoke<string | null>("take_initial_query"),
  search: (params: SearchParams) => invoke<SearchResponse>("search", { params }),
  status: () => invoke<StatusResponse>("status"),
  getConfig: () => invoke<ServiceConfig>("get_config"),
  setConfig: (config: ServiceConfig) => invoke<void>("set_config", { config }),
  rescan: () => invoke<void>("rescan"),
  exportResults: (params: SearchParams) => invoke<string | null>("export_results", { params }),
  fileAction: (action: FileAction, path: string) => invoke<void>("file_action", { action, path }),
  copyFiles: (paths: string[], cut: boolean) => invoke<void>("copy_files", { paths, cut }),
  deletePaths: (paths: string[], permanent: boolean) => invoke<boolean>("delete_paths", { paths, permanent }),
  renamePath: (path: string, newName: string) => invoke<string>("rename_path", { path, newName }),
  icons: (keys: string[]) => invoke<Record<string, string>>("icons", { keys }),
  thumbnail: (path: string, size: number) => invoke<string | null>("thumbnail", { path, size }),
  textPreview: (path: string) => invoke<string | null>("text_preview", { path }),
  dragIcon: () => invoke<string>("drag_icon"),
  setHotkey: (hotkey: string) => invoke<void>("set_hotkey", { hotkey }),
  getAutostart: () => invoke<boolean>("get_autostart"),
  setAutostart: (enabled: boolean) => invoke<void>("set_autostart", { enabled }),
  installService: () => invoke<void>("install_service"),
  agentsList: () => invoke<AgentInfo[]>("agents_list"),
  /** Devolve as falhas por agente (lista vazia = tudo certo). */
  agentsSet: (ids: string[], enabled: boolean) => invoke<string[]>("agents_set", { ids, enabled }),
  agentsSnippet: () => invoke<string>("agents_snippet"),
  pickFolder: () => invoke<string | null>("pick_folder"),
  quit: () => invoke<void>("quit_app"),
};

export function fullPath(r: Row): string {
  return r.path.endsWith("\\") ? r.path + r.name : `${r.path}\\${r.name}`;
}

export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  try {
    return JSON.stringify(e) ?? "Erro desconhecido";
  } catch {
    return "Erro desconhecido";
  }
}
