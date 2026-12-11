// Typed wrappers over the Rust commands. Every call rejects with an `AppError`.

import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  AiSettings,
  AiStatus,
  AnimationSpec,
  AppError,
  AppInfo,
  AppKind,
  AppLog,
  AppsStatus,
  BatchStart,
  Chat,
  ChatSummary,
  CollageSpec,
  ComfyTemplate,
  Comparison,
  EditorInfo,
  EnhanceChoice,
  EnhanceRequest,
  Estimate,
  FileEntry,
  FileInfo,
  FolderListing,
  FoundServer,
  Expand,
  GenerateRequest,
  GeneratedRecord,
  GenerationOptions,
  GeneratorService,
  Upscaler,
  ModelHit,
  ModelKind,
  PreviewImage,
  SearchPage,
  ModelList,
  PictureParameters,
  Stroke,
  Style,
  TemplateDraft,
  TemplateSlot,
  Generated,
  IconRequest,
  ImageFormat,
  JobInfo,
  JournalEntry,
  Kit,
  PdfSpec,
  Permission,
  Pipeline,
  Recipe,
  RenderInfo,
  SearchSource,
  Sequence,
  ServerConfig,
  ServerStatus,
  Settings,
  SocialSize,
  Step,
  UndoReport,
  UpdateInfo,
  UpdateStatus,
  VideoContinuation,
  VideoRequest,
  VideoSetup,
  VideoSourceChoice,
  VisionTask,
  WatchRule,
  WebImage,
  WebInspected,
  WebKitRequest,
  WebSearchPage,
  WebSource,
} from "../types";

export function isAppError(value: unknown): value is AppError {
  return typeof value === "object" && value !== null && typeof (value as AppError).code === "string";
}

/** Turns anything thrown by `invoke` into an `AppError`. */
export function toAppError(value: unknown): AppError {
  if (isAppError(value)) {
    return value;
  }
  return { code: "unknown", params: { message: String(value) } };
}

/** One transparent pixel: the drag plugin wants a picture for the cursor. */
const DRAG_ICON =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  appQuit: () => invoke<void>("app_quit"),
  windowShow: () => invoke<void>("window_show"),
  /** Files PixelIt was started with; handed out once. */
  openedFiles: () => invoke<string[]>("opened_files"),
  settingsGet: () => invoke<Settings>("settings_get"),
  /** Saves and applies settings; returns what was stored. */
  settingsSet: (settings: Settings) => invoke<Settings>("settings_set", { settings }),
  changelog: () => invoke<string>("changelog"),

  updateStatus: () => invoke<UpdateStatus>("update_status"),
  /** Starts a check for updates; the progress arrives as `update:status` events. */
  updateCheck: () => invoke<void>("update_check"),
  /** Downloads and installs the version found, after the user agreed to it. */
  updateInstall: () => invoke<void>("update_install"),

  jobsList: () => invoke<JobInfo[]>("jobs_list"),
  jobCancel: (id: number) => invoke<void>("job_cancel", { id }),
  jobPause: (id: number, paused: boolean) => invoke<void>("job_pause", { id, paused }),
  jobsClear: () => invoke<void>("jobs_clear"),

  pickFiles: (multiple: boolean) => invoke<string[]>("pick_files", { multiple }),
  pickFile: (name: string, extensions: string[]) => invoke<string | null>("pick_file", { name, extensions }),
  pickFolder: (start?: string) => invoke<string | null>("pick_folder", { start: start ?? null }),
  pickSave: (fileName: string, name: string, extensions: string[]) =>
    invoke<string | null>("pick_save", { fileName, name, extensions }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  revealLogs: () => invoke<void>("reveal_logs"),
  cacheInfo: () => invoke<{ bytes: number }>("cache_info"),
  cacheClear: () => invoke<{ bytes: number }>("cache_clear"),
  fontsList: () => invoke<string[]>("fonts_list"),

  folderList: (folder: string) => invoke<FolderListing>("folder_list", { folder }),
  /** Pictures among files and folders, as a drop or a dialog gives them. */
  filesExpand: (inputs: string[], recursive: boolean) => invoke<FileEntry[]>("files_expand", { inputs, recursive }),
  fileInfo: (path: string) => invoke<FileInfo>("file_info", { path }),
  /** Moves files to the Recycle Bin. */
  filesTrash: (paths: string[]) => invoke<number>("files_trash", { paths }),

  editorOpen: (path: string, maxSide: number, page = 0) =>
    invoke<EditorInfo>("editor_open", { path, maxSide, page }),
  /** Rejects with `cancelled` when a newer render replaced this one. */
  editorRender: (id: number, steps: Step[], confirmed: boolean) =>
    invoke<RenderInfo>("editor_render", { id, steps, confirmed }),
  editorClose: (id: number) => invoke<void>("editor_close", { id }),
  /** Saves a picture from the clipboard (base64) and returns its path. */
  pasteImage: (data: string) => invoke<string>("paste_image", { data }),
  captureScreen: () => invoke<string>("capture_screen"),

  /** Queues a batch; the report is the result of the returned job. */
  batchStart: (request: BatchStart) => invoke<number>("batch_start", { request }),
  exportEstimate: (path: string, pipeline: Pipeline) => invoke<Estimate>("export_estimate", { path, pipeline }),
  compareFormats: (path: string, pipeline: Pipeline, formats: ImageFormat[]) =>
    invoke<Comparison[]>("compare_formats", { path, pipeline, formats }),

  recipesList: () => invoke<Recipe[]>("recipes_list"),
  recipeSave: (recipe: Recipe) => invoke<Recipe>("recipe_save", { recipe }),
  recipeRemove: (id: string) => invoke<boolean>("recipe_remove", { id }),
  recipeExport: (id: string, path: string) => invoke<void>("recipe_export", { id, path }),
  recipeImport: (path: string) => invoke<Recipe>("recipe_import", { path }),

  watchList: () => invoke<WatchRule[]>("watch_list"),
  watchSave: (rule: WatchRule) => invoke<WatchRule>("watch_save", { rule }),
  watchRemove: (id: string) => invoke<boolean>("watch_remove", { id }),

  journalList: () => invoke<JournalEntry[]>("journal_list"),
  journalClear: () => invoke<void>("journal_clear"),
  journalUndo: (undoId: string) => invoke<UndoReport>("journal_undo", { undoId }),

  iconsGenerate: (request: IconRequest) => invoke<Generated>("icons_generate", { request }),
  socialSizes: () => invoke<SocialSize[]>("social_sizes"),
  socialGenerate: (source: string, folder: string, ids: string[], quality: number) =>
    invoke<Generated>("social_generate", { source, folder, ids, quality }),
  webKitGenerate: (request: WebKitRequest) => invoke<Generated>("web_kit_generate", { request }),
  collageCreate: (files: string[], spec: CollageSpec, output: string, quality: number) =>
    invoke<string>("collage_create", { files, spec, output, quality }),
  pdfCreate: (files: string[], spec: PdfSpec, output: string) => invoke<string>("pdf_create", { files, spec, output }),
  animationCreate: (files: string[], spec: AnimationSpec, output: string, quality: number) =>
    invoke<string>("animation_create", { files, spec, output, quality }),
  /** The groups are the result of the returned job. */
  duplicatesFind: (folder: string, recursive: boolean, tolerance: number) =>
    invoke<number>("duplicates_find", { folder, recursive, tolerance }),

  aiStatus: () => invoke<AiStatus>("ai_status"),
  aiSettingsSet: (settings: AiSettings) => invoke<AiSettings>("ai_settings_set", { settings }),
  componentInstall: (id: string) => invoke<number>("component_install", { id }),
  componentRemove: (id: string) => invoke<void>("component_remove", { id }),
  aiKeySet: (host: string, key: string) => invoke<void>("ai_key_set", { host, key }),
  aiKeyHas: (host: string) => invoke<boolean>("ai_key_has", { host }),
  aiKeyDelete: (host: string) => invoke<void>("ai_key_delete", { host }),
  aiDiscover: () => invoke<FoundServer[]>("ai_discover"),
  appsStatus: () => invoke<AppsStatus>("apps_status"),
  appsLog: (kind: AppKind) => invoke<AppLog>("apps_log", { kind }),
  appsLogClear: (kind: AppKind) => invoke<void>("apps_log_clear", { kind }),
  appsSetHome: (kind: AppKind, home: string) => invoke<void>("apps_set_home", { kind, home }),
  appsUseStability: (kind: AppKind) => invoke<void>("apps_use_stability", { kind }),
  appsFillModels: () => invoke<void>("apps_fill_models"),
  appsInstall: (kind: AppKind, home: string, replace: boolean) =>
    invoke<number>("apps_install", { kind, home, replace }),
  appsRemove: (kind: AppKind) => invoke<void>("apps_remove", { kind }),
  appsStart: (kind: AppKind) => invoke<void>("apps_start", { kind }),
  appsStop: (kind: AppKind) => invoke<void>("apps_stop", { kind }),
  appsOpen: (kind: AppKind) => invoke<void>("apps_open", { kind }),
  appsCheckUpdate: (kind: AppKind) => invoke<UpdateInfo>("apps_check_update", { kind }),
  appsUpdate: (kind: AppKind) => invoke<number>("apps_update", { kind }),
  appsSearch: (
    source: SearchSource,
    text: string,
    kind: ModelKind,
    sort: string,
    period: string,
    baseModel: string,
    hideInstalled: boolean,
    cursor: string,
  ) =>
    invoke<SearchPage>("apps_search", {
      source,
      text,
      kind,
      sort,
      period,
      baseModel,
      hideInstalled,
      cursor,
    }),
  appsDownload: (hit: ModelHit) => invoke<number>("apps_download", { hit }),
  appsPreview: (url: string) => invoke<PreviewImage>("apps_preview", { url }),
  kitsList: () => invoke<Kit[]>("kits_list"),
  kitInstall: (id: string) => invoke<number>("kit_install", { id }),
  aiModels: (url: string) => invoke<string[]>("ai_models", { url }),
  /** The history entry is the result of the returned job. */
  generateStart: (
    request: GenerateRequest,
    source: string | null,
    strokes: Stroke[],
    expand: Expand,
    confirmed: boolean,
    /** 1 keeps the size and runs the upscaler. 2 or 4 enlarges. 0 keeps the generated size. */
    upscale: number,
  ) => invoke<number>("generate_start", { start: { request, source, strokes, expand, confirmed, upscale } }),
  templatesList: () => invoke<ComfyTemplate[]>("templates_list"),
  /** What a file would be added as. Rejects for a graph saved in the interface format. */
  templateInspect: (path: string) => invoke<TemplateDraft>("template_inspect", { path }),
  templateImport: (path: string, name: string, slots: TemplateSlot[]) =>
    invoke<ComfyTemplate>("template_import", { path, name, slots }),
  templateRemove: (id: string) => invoke<boolean>("template_remove", { id }),
  generationModels: (provider: string) => invoke<ModelList>("generation_models", { provider }),
  /** Samplers, schedules, VAE and LoRA files. Rejects when the generator does not answer. */
  generationOptions: (provider: string) => invoke<GenerationOptions>("generation_options", { provider }),
  generatorStatus: (provider: string) => invoke<GeneratorService>("generator_status", { provider }),
  promptImprove: (text: string, confirmed: boolean) => invoke<string>("prompt_improve", { text, confirmed }),
  promptTranslate: (text: string, source: "local" | "assistant", confirmed: boolean) =>
    invoke<string>("prompt_translate", { text, with: source, confirmed }),
  pictureParameters: (path: string) => invoke<PictureParameters | null>("picture_parameters", { path }),
  generatedList: () => invoke<GeneratedRecord[]>("generated_list"),
  generatedDelete: (files: string[]) => invoke<number>("generated_delete", { files }),
  generatedFavorite: (file: string, on: boolean) => invoke<boolean>("generated_favorite", { file, on }),
  generatedExport: (files: string[], folder: string) => invoke<string[]>("generated_export", { files, folder }),
  /** The history entry is the result of the returned job. */
  generatedUpscale: (file: string, factor: number) => invoke<number>("generated_upscale", { file, factor }),
  /** Detail painted in at the same size. The history entry is the result of the returned job. */
  generatedRefine: (file: string, confirmed: boolean) => invoke<number>("generated_refine", { file, confirmed }),
  /** Copies one generated file to the place the user chose. */
  generatedSaveAs: (file: string, target: string) => invoke<void>("generated_save_as", { file, target }),
  /** The video sources with the tasks, lengths and shapes each one takes. */
  videoOptions: () => invoke<VideoSourceChoice[]>("video_options"),
  /** What local video still needs: the engine, FFmpeg, a kit of models and the size of their downloads. */
  videoSetup: () => invoke<VideoSetup>("video_setup"),
  /** Installs what local video still needs as one job. */
  videoPrepare: () => invoke<number>("video_prepare"),
  /**
   * The history entry is the result of the returned job. With `continues`
   * the clip is the next piece of that one, and the result is the clip
   * joined from all the pieces.
   */
  videoStart: (request: VideoRequest, confirmed: boolean, continues = "") =>
    invoke<number>("video_start", { request, confirmed, continues }),
  /** Takes the last frame of a clip for its next piece and tells the request the clip was made with. */
  videoContinue: (file: string) => invoke<VideoContinuation>("video_continue", { file }),
  /** What is in place for making clips sharper and smoother. */
  videoEnhanceOptions: () => invoke<EnhanceChoice>("video_enhance_options"),
  /** The history entry of the better clip is the result of the returned job. */
  videoEnhance: (request: EnhanceRequest, confirmed: boolean) => invoke<number>("video_enhance", { request, confirmed }),
  sequencesList: () => invoke<Sequence[]>("sequences_list"),
  /** Keeps the order, the kept parts and the texts of a storyboard. */
  sequenceSave: (sequence: Sequence) => invoke<Sequence>("sequence_save", { sequence }),
  /** The storyboard a clip belongs to; a clip without one starts its own. */
  sequenceOpen: (file: string) => invoke<Sequence>("sequence_open", { file }),
  /** Forgets a storyboard; its clips stay in the history. */
  sequenceRemove: (id: string) => invoke<boolean>("sequence_remove", { id }),
  /** Makes a piece again; `joint` starts it from the frame the piece before ends with now. The storyboard is the result of the job. */
  sequenceRegenerate: (id: string, index: number, joint: boolean, confirmed: boolean) =>
    invoke<number>("sequence_regenerate", { remake: { id, index, joint }, confirmed }),
  /** Joins the pieces into a new clip; its history entry is the result of the job. */
  sequenceBuild: (id: string) => invoke<number>("sequence_build", { id }),
  /** Cuts the part between two moments out of a clip; an end of 0 keeps the rest. */
  videoTrim: (file: string, startMs: number, endMs: number) =>
    invoke<GeneratedRecord>("video_trim", { file, startMs, endMs }),
  /** Keeps a frame of a clip, sent as a PNG in Base64, and returns its file. */
  videoFrame: (file: string, data: string) => invoke<string>("video_frame", { file, data }),
  upscalersList: () => invoke<Upscaler[]>("upscalers_list"),
  stylesList: () => invoke<Style[]>("styles_list"),
  styleSave: (style: Style) => invoke<Style>("style_save", { style }),
  styleRemove: (id: string) => invoke<boolean>("style_remove", { id }),
  stylesImport: (path: string) => invoke<Style[]>("styles_import", { path }),
  stylesExport: (path: string, ids: string[]) => invoke<void>("styles_export", { path, ids }),
  visionStart: (files: string[], task: VisionTask, apply: boolean, confirmed: boolean) =>
    invoke<number>("vision_start", { start: { files, task, apply, confirmed } }),

  /** Looks what a link leads to: a picture, or a page with pictures. */
  webInspect: (url: string) => invoke<WebInspected>("web_inspect", { url }),
  /** Searches a catalogue; `page` starts at 1. */
  webSearch: (source: WebSource, query: string, page: number) =>
    invoke<WebSearchPage>("web_search", { source, query, page }),
  /** Downloads a picture for the list of what was found; returns the path of the file. */
  webPreview: (url: string, page: string | null) => invoke<string>("web_preview", { url, page }),
  /** The saved files are the result of the returned job. */
  webDownload: (images: WebImage[], title: string) => invoke<number>("web_download", { download: { images, title } }),

  chatsList: () => invoke<ChatSummary[]>("chats_list"),
  chatGet: (id: string) => invoke<Chat>("chat_get", { id }),
  chatRemove: (id: string) => invoke<boolean>("chat_remove", { id }),
  chatBusy: () => invoke<boolean>("chat_busy"),
  /** Returns the id of the conversation; the answer arrives as events. */
  chatSend: (id: string | null, text: string, files: string[]) => invoke<string>("chat_send", { id, text, files }),
  chatApprove: (callId: string, allowed: boolean) => invoke<void>("chat_approve", { callId, allowed }),
  chatCancel: () => invoke<void>("chat_cancel"),

  mcpStatus: () => invoke<ServerStatus[]>("mcp_status"),
  mcpServers: () => invoke<ServerConfig[]>("mcp_servers"),
  mcpServerSave: (server: ServerConfig) => invoke<ServerConfig>("mcp_server_save", { server }),
  mcpServerRemove: (id: string) => invoke<boolean>("mcp_server_remove", { id }),
  mcpToolPermission: (id: string, tool: string, permission: Permission) =>
    invoke<void>("mcp_tool_permission", { id, tool, permission }),
  mcpReconnect: (id: string) => invoke<void>("mcp_reconnect", { id }),
  mcpSnippet: () => invoke<unknown>("mcp_snippet"),

  /** Starts dragging files out of the window, into Explorer or another program. */
  dragFiles: (paths: string[]) =>
    invoke<void>("plugin:drag|start_drag", { item: paths, image: DRAG_ICON, onEvent: new Channel<unknown>() }),
};
