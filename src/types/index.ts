// Shapes of the data exchanged with the Rust core. They mirror the serde
// models of the crates: `pixelit-core` (pipeline), `pixelit-engine`,
// `pixelit-ai`, `pixelit-tools`, `pixelit-mcp` and `src-tauri`.

export type Language = "ru" | "en" | "de" | "es" | "fr" | "pt" | "pl" | "tr" | "zh" | "ja" | "ko";

export const LANGUAGES: ReadonlyArray<{ code: Language; name: string }> = [
  { code: "en", name: "English" },
  { code: "ru", name: "Русский" },
  { code: "de", name: "Deutsch" },
  { code: "es", name: "Español" },
  { code: "fr", name: "Français" },
  { code: "pt", name: "Português" },
  { code: "pl", name: "Polski" },
  { code: "tr", name: "Türkçe" },
  { code: "zh", name: "中文" },
  { code: "ja", name: "日本語" },
  { code: "ko", name: "한국어" },
];

export interface AppError {
  code: string;
  params?: Record<string, string>;
}

/** `#rrggbb` or `#rrggbbaa`. */
export type Color = string;

export type ImageFormat =
  | "jpeg"
  | "png"
  | "webp"
  | "avif"
  | "jxl"
  | "tiff"
  | "bmp"
  | "gif"
  | "ico"
  | "heic"
  | "raw"
  | "svg"
  | "psd"
  | "pdf";

/** Formats PixelIt writes. */
export const OUTPUT_FORMATS = ["jpeg", "png", "webp", "avif", "jxl", "tiff", "bmp", "gif", "ico"] as const;
export type WritableFormat = (typeof OUTPUT_FORMATS)[number];

// Pipeline

export type Anchor =
  | "topLeft"
  | "top"
  | "topRight"
  | "left"
  | "center"
  | "right"
  | "bottomLeft"
  | "bottom"
  | "bottomRight";

export type ResizeMode = "fit" | "fill" | "exact" | "percent" | "longSide" | "shortSide" | "width" | "height";
export type ResizeFilter =
  | "nearest"
  | "box"
  | "bilinear"
  | "hamming"
  | "catmullRom"
  | "mitchell"
  | "gaussian"
  | "lanczos3";

export interface ResizeOp {
  type: "resize";
  mode: ResizeMode;
  width: number;
  height: number;
  percent: number;
  filter: ResizeFilter;
  gammaCorrect: boolean;
  upscale: boolean;
}

export interface CropOp {
  type: "crop";
  mode: "rect" | "aspect";
  x: number;
  y: number;
  width: number;
  height: number;
  aspectWidth: number;
  aspectHeight: number;
  anchor: Anchor;
}

export interface RotateOp {
  type: "rotate";
  angle: number;
  expand: boolean;
  background: Color;
}

export interface FlipOp {
  type: "flip";
  horizontal: boolean;
  vertical: boolean;
}

export interface AdjustOp {
  type: "adjust";
  exposure: number;
  brightness: number;
  contrast: number;
  highlights: number;
  shadows: number;
  saturation: number;
  vibrance: number;
  temperature: number;
  tint: number;
  curve: Array<[number, number]>;
}

export type FilterKind = "sharpen" | "blur" | "denoise" | "grain" | "vignette" | "grayscale" | "sepia" | "invert";

export interface FilterOp {
  type: "filter";
  kind: FilterKind;
  amount: number;
  radius: number;
}

export interface WatermarkOp {
  type: "watermark";
  kind: "text" | "image";
  text: string;
  font: string;
  size: number;
  color: Color;
  image: string;
  scale: number;
  anchor: Anchor;
  margin: number;
  opacity: number;
  rotation: number;
  tile: boolean;
  tileGap: number;
}

export type ShapeKind = "arrow" | "line" | "rect" | "ellipse" | "pen" | "text" | "highlight" | "blur" | "pixelate";

export interface Shape {
  kind: ShapeKind;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  color: Color;
  width: number;
  fill: boolean;
  text: string;
  font: string;
  size: number;
  points: Array<[number, number]>;
}

export interface AnnotateOp {
  type: "annotate";
  shapes: Shape[];
}

export interface RemoveBackgroundOp {
  type: "removeBackground";
  model: string;
  background: Color | null;
  /** Areas painted by hand that stay as they are. */
  keep: Stroke[];
}

export interface UpscaleOp {
  type: "upscale";
  model: string;
  factor: number;
}

export interface RestoreFacesOp {
  type: "restoreFaces";
  model: string;
  strength: number;
}

export interface Stroke {
  points: Array<[number, number]>;
  width: number;
}

export interface InpaintOp {
  type: "inpaint";
  model: string;
  strokes: Stroke[];
  prompt: string;
}

export interface AiEditOp {
  type: "aiEdit";
  prompt: string;
  /** Area to change; without strokes the whole picture is changed. */
  strokes: Stroke[];
  /** From 0 to 100. */
  strength: number;
  /** Number of the attempt: another number asks for another result. */
  variant: number;
  /** Empty uses the generator from the settings. */
  provider: string;
  /** Empty uses the model of that generator. */
  model: string;
  /** ComfyUI template: a name from the library, `builtin`, or empty for the one of the settings. */
  template: string;
  /** Files of pictures that show what the result should look like, at most four. */
  references: string[];
}

/** The generator goes over the picture, adds fine detail and keeps what it shows. */
export interface AiDetailOp {
  type: "aiDetail";
  /** What the picture shows. Empty sends a short description that asks for detail. */
  prompt: string;
  /** Area to paint detail in; without strokes it is the whole picture. */
  strokes: Stroke[];
  /** From 0 to 100. */
  strength: number;
  /** Number of the attempt: another number asks for another result. */
  variant: number;
  /** Empty uses the generator from the settings. */
  provider: string;
  /** Empty uses the model of that generator. */
  model: string;
  /** ComfyUI template: a name from the library, `builtin`, or empty for the one of the settings. */
  template: string;
  /** Files of pictures that show what the result should look like, at most four. */
  references: string[];
  /** Empty uses the settings. */
  negative: string;
  /** 0 uses the settings. */
  steps: number;
  /** 0 uses the settings. */
  cfg: number;
  /** Ignored by a generator that takes none. */
  tuning: Tuning;
  /** Empty with `factor` 0 leaves the generator on its own. `builtin` is Real-ESRGAN. */
  upscaler: string;
  /** 0 is the generator alone. 1 keeps the size. 2 or 4 enlarges. */
  factor: number;
  /** Whether the generator paints after the upscaler. Ignored when `factor` is 0. */
  refine: boolean;
}

/** A clip made by a video model once the picture is written. The picture itself passes through. */
export interface AiVideoOp {
  type: "aiVideo";
  /** `image` starts the clip from the picture; `text` sends the prompt alone. */
  task: "image" | "text";
  /** An empty prompt makes no clip. */
  prompt: string;
  /** `comfy`, `kling`, `luma` or `runway`; empty is the first source that is ready. */
  source: string;
  /** ComfyUI template; empty is the first one for the task. */
  template: string;
  /** Seconds; 0 leaves the length to the source. */
  duration: number;
  /** Width to height, as `16:9`; empty leaves it to the source. */
  aspect: string;
  /** `720p` and the like; empty leaves it to the source. */
  resolution: string;
}

export type Op =
  | ResizeOp
  | CropOp
  | RotateOp
  | FlipOp
  | AdjustOp
  | FilterOp
  | WatermarkOp
  | AnnotateOp
  | RemoveBackgroundOp
  | UpscaleOp
  | RestoreFacesOp
  | InpaintOp
  | AiEditOp
  | AiDetailOp
  | AiVideoOp;

export type OpKind = Op["type"];

export interface Step {
  id: string;
  enabled: boolean;
  op: Op;
}

export type OutputFormat = "same" | "auto" | WritableFormat;

export type Target = { kind: "none" } | { kind: "bytes"; bytes: number } | { kind: "quality"; score: number };

export interface MetadataPolicy {
  mode: "keep" | "strip" | "custom";
  keepExif: boolean;
  keepGps: boolean;
  keepXmp: boolean;
  keepIcc: boolean;
  copyright: string;
  author: string;
}

export type Destination =
  | { kind: "sameFolder" }
  | { kind: "subfolder"; name: string }
  | { kind: "folder"; path: string };

export type Conflict = "rename" | "overwrite" | "skip";

export interface OutputSpec {
  format: OutputFormat;
  autoFormats: ImageFormat[];
  quality: number;
  lossless: boolean;
  effort: "fast" | "balanced" | "max";
  depth: "auto" | "eight" | "sixteen";
  subsampling: "auto" | "full" | "half";
  progressive: boolean;
  target: Target;
  metadata: MetadataPolicy;
  color: "srgb" | "original";
  background: Color;
  naming: string;
  destination: Destination;
  conflict: Conflict;
  replaceOriginal: boolean;
  keepStructure: boolean;
}

export interface Pipeline {
  version: number;
  steps: Step[];
  output: OutputSpec;
}

// Engine

export interface AgentAccess {
  folders: string[];
  allowOverwrite: boolean;
  allowDelete: boolean;
  allowDownloads: boolean;
  allowCloud: boolean;
}

export interface Settings {
  /** Empty follows the operating system. */
  language: string;
  theme: "system" | "light" | "dark";
  threads: number;
  memoryLimitMb: number;
  output: OutputSpec;
  confirmOverwrite: boolean;
  confirmDelete: boolean;
  thumbCacheMb: number;
  closeToTray: boolean;
  startMinimized: boolean;
  autostart: boolean;
  contextMenu: boolean;
  checkUpdates: boolean;
  updateChannel: "stable" | "beta";
  seenVersion: string;
  /** Newer version the user chose to skip. */
  skippedVersion: string;
  captureHotkey: string;
  pdfiumFolder: string;
  /** Folder for pictures downloaded from the web; empty keeps them in the application data. */
  downloadFolder: string;
  agents: AgentAccess;
  recentFolders: string[];
}

/** The operating system PixelIt runs on. */
export type Platform = "windows" | "macos" | "linux";

export interface AppInfo {
  version: string;
  dataDir: string;
  portable: boolean;
  installed: boolean;
  platform: Platform;
  systemLanguage: Language;
  language: Language;
}

export type UpdateState =
  | "idle"
  | "checking"
  | "upToDate"
  | "available"
  | "downloading"
  | "ready"
  | "installing"
  | "failed";

export interface UpdateStatus {
  state: UpdateState;
  version: string | null;
  notes: string | null;
  downloaded: number;
  total: number;
  portable: boolean;
}

export type JobState = "queued" | "running" | "paused" | "done" | "failed" | "cancelled";

/** One file of a kit of models. */
export interface KitFile {
  name: string;
  kind: ModelKind;
  bytes: number;
  /** Where the file lies; empty when it has not been downloaded. */
  path: string;
}

/** The model files one kind of work needs, with what runs them: ComfyUI templates or the built-in video engine. */
export interface Kit {
  id: string;
  name: string;
  /** The page of the models, where their terms are accepted. */
  page: string;
  licence: string;
  /** The name of the licence, when the kit tells it. */
  terms: string;
  /** Whether the repository asks for consent before a download. */
  gated: boolean;
  /** Whether the built-in engine runs the kit; ComfyUI runs the others. */
  engine: boolean;
  /** Whether the clips of the kit come with sound. */
  sound: boolean;
  /** Video memory the kit is comfortable with, in gigabytes; 0 when it is not told. */
  memoryGb: number;
  /** The oldest ComfyUI the templates run on. */
  needs: string;
  /** Whether the installed ComfyUI is known to be older than that. */
  outdated: boolean;
  files: KitFile[];
  templates: string[];
  /** The folder the files lie in; while some are missing, the folder they are downloaded into. Empty when there is no place for them yet. */
  folder: string;
  missingBytes: number;
  ready: boolean;
}

export interface JobInfo {
  id: number;
  kind: string;
  title: string;
  lane: "cpu" | "gpu" | "io";
  state: JobState;
  done: number;
  total: number;
  current: string;
  etaSeconds: number | null;
  error: AppError | null;
  result: unknown;
}

export interface FileEntry {
  path: string;
  name: string;
  bytes: number;
  /** Milliseconds since 1970. */
  modified: number;
}

export interface FolderListing {
  folder: string;
  parent: string | null;
  folders: FileEntry[];
  files: FileEntry[];
}

export interface SourceInfo {
  format: ImageFormat | null;
  width: number;
  height: number;
  bits: number;
  hasAlpha: boolean;
  frames: number;
  orientation: number;
  hasIcc: boolean;
  hasExif: boolean;
  hasXmp: boolean;
}

export interface FileInfo {
  file: FileEntry;
  info: SourceInfo;
}

export interface EditorInfo {
  id: number;
  path: string;
  width: number;
  height: number;
  scale: number;
  info: SourceInfo;
}

export interface Histogram {
  red: number[];
  green: number[];
  blue: number[];
  luma: number[];
}

export interface RenderInfo {
  version: number;
  width: number;
  height: number;
  histogram: Histogram;
}

export interface Outcome {
  source: string;
  output: string;
  status: "done" | "skipped";
  format: ImageFormat;
  width: number;
  height: number;
  sourceBytes: number;
  outputBytes: number;
  quality: number | null;
  score: number | null;
  targetMissed: boolean;
  replaced: boolean;
  sourceTrashed: boolean;
}

export interface BatchItem {
  source: string;
  outcome: Outcome | null;
  error: AppError | null;
  elapsedMs: number;
}

export interface BatchReport {
  items: BatchItem[];
  done: number;
  skipped: number;
  failed: number;
  sourceBytes: number;
  outputBytes: number;
  elapsedMs: number;
  cancelled: boolean;
  folder: string;
  undoId: string | null;
}

export interface BatchStart {
  title: string;
  inputs: string[];
  recursive: boolean;
  pipeline: Pipeline;
  confirmed?: boolean;
}

export interface Estimate {
  bytes: number;
  sourceBytes: number;
  format: ImageFormat;
  width: number;
  height: number;
  quality: number | null;
  score: number | null;
  targetMissed: boolean;
}

export interface Comparison {
  format: ImageFormat;
  bytes: number;
  quality: number | null;
  score: number | null;
  elapsedMs: number;
  error: AppError | null;
}

export interface Recipe {
  id: string;
  name: string;
  description: string;
  pipeline: Pipeline;
  builtin: boolean;
  pinned: boolean;
  updated: number;
}

export interface WatchRule {
  id: string;
  name: string;
  folder: string;
  recursive: boolean;
  recipeId: string;
  enabled: boolean;
  settleMs: number;
}

export interface JournalEntry {
  id: string;
  /** Seconds since 1970. */
  time: number;
  kind: string;
  title: string;
  done: number;
  skipped: number;
  failed: number;
  sourceBytes: number;
  outputBytes: number;
  elapsedMs: number;
  cancelled: boolean;
  folder: string;
  undoId: string | null;
  errors: Array<{ path: string; error: AppError | null }>;
  /** For downloads: where every file came from. Absent for everything else. */
  origins?: JournalOrigin[];
}

/** Where a downloaded file came from and on what terms it may be used. */
export interface JournalOrigin {
  path: string;
  url: string;
  page: string;
  author: string;
  license: string;
  licenseUrl: string;
}

/** Catalogues of pictures that are searched without an account. */
export type WebSource = "openverse" | "commons";

export const WEB_SOURCES: readonly WebSource[] = ["openverse", "commons"];

/** A picture of the web with what is known about where it comes from. */
export interface WebImage {
  /** The address of the picture in its best size. */
  url: string;
  /** A smaller copy, when the source has one; otherwise the same address. */
  preview: string;
  title: string;
  /** The size in pixels; zero when the source does not tell it. */
  width: number;
  height: number;
  /** The page the picture was found on. */
  page: string;
  author: string;
  license: string;
  licenseUrl: string;
  /** The catalogue or the site the picture comes from. */
  source: string;
  /** The picture the page is about: its cover, or the pin itself. */
  main: boolean;
}

/** What a link leads to. */
export interface WebInspected {
  /** The address that answered, after redirects. */
  url: string;
  title: string;
  /** The link is a picture itself, not a page. */
  direct: boolean;
  images: WebImage[];
}

export interface WebSearchPage {
  images: WebImage[];
  /** Whether the next page has something. */
  more: boolean;
}

/** The result of a download job. */
export interface WebDownloaded {
  files: string[];
  failed: Array<{ url: string; error: AppError }>;
  folder: string;
}

export interface UndoReport {
  removed: number;
  restored: number;
  changed: number;
  missing: number;
}

export type IconPreset = "favicon" | "pwa" | "windows" | "android" | "ios" | "macos";

export interface IconRequest {
  source: string;
  folder: string;
  presets: IconPreset[];
  padding: number;
  background: Color | null;
  appName: string;
}

export interface Generated {
  folder: string;
  files: string[];
  snippet: string;
  blurhash: string;
}

export interface SocialSize {
  id: string;
  width: number;
  height: number;
}

export interface WebKitRequest {
  source: string;
  folder: string;
  widths: number[];
  formats: ImageFormat[];
  quality: number;
  alt: string;
  sizes: string;
  urlPrefix: string;
}

export interface CollageSpec {
  columns: number;
  cellWidth: number;
  cellHeight: number;
  gap: number;
  background: Color;
  fill: boolean;
}

export interface PdfSpec {
  dpi: number;
  quality: number;
  title: string;
}

export interface AnimationSpec {
  delayMs: number;
  loopCount: number;
  width: number;
  height: number;
}

export interface DuplicateFile {
  path: string;
  bytes: number;
  width: number;
  height: number;
  distance: number;
}

export interface DuplicateGroup {
  exact: boolean;
  files: DuplicateFile[];
}

// AI

export interface Endpoint {
  url: string;
  model: string;
}

export type GenerationProvider = "none" | "comfy" | "forge" | "sdCpp" | "cloud" | "ideogram";

/** One LoRA file laid over a checkpoint. */
export interface Lora {
  name: string;
  weight: number;
}

/** A textual inversion file. It works as a word of a prompt, so it is named there. */
export interface Embedding {
  name: string;
  /** 1 is a plain word. */
  weight: number;
  /** Named in the negative prompt rather than in the prompt. */
  negative: boolean;
}

/**
 * What shapes a picture besides the checkpoint. ComfyUI and Forge take these;
 * every name is the one that generator lists. Empty keeps its usual choice.
 */
export interface Tuning {
  sampler: string;
  scheduler: string;
  vae: string;
  /** A text encoder loaded apart from the checkpoint. Empty uses the one inside it. */
  clip: string;
  /** The family of that text encoder, as ComfyUI names it. Empty is the usual one. */
  clipType: string;
  loras: Lora[];
  embeddings: Embedding[];
}

export interface ModelDefaults {
  width: number;
  height: number;
  steps: number;
  cfg: number;
  tuning: Tuning;
}

/** What a generator offers besides checkpoints. */
export interface GenerationOptions {
  /** False when the generator takes none of this. */
  supported: boolean;
  samplers: string[];
  schedulers: string[];
  vaes: string[];
  /** Text encoders that load apart from a checkpoint, and the families the generator knows. */
  clips: string[];
  clipTypes: string[];
  loras: string[];
  embeddings: string[];
  /** The sampler and the schedule used when none is chosen; empty when the generator decides. */
  sampler: string;
  scheduler: string;
  /** The family of a text encoder used when none is chosen. */
  clipType: string;
}

export type HistoryView = "groups" | "grid" | "list";

export type ServiceState = "ready" | "starting" | "stopped" | "missing" | "remote";

/** How the generator of the studio stands. `remote` shows nothing. */
export interface GeneratorService {
  state: ServiceState;
  /** Started by PixelIt, so it can be stopped from the studio. */
  ours: boolean;
  app: AppKind | "";
}

export interface Generation {
  provider: GenerationProvider;
  comfyUrl: string;
  comfyCheckpoint: string;
  /** A file from before the library of templates; it is listed there as a template of its own. */
  comfyWorkflow: string;
  /** The template used when a request names none: a name from the library, `builtin` or `file`. Empty is the file above, or the built-in graph. */
  comfyTemplate: string;
  forgeUrl: string;
  forgeCheckpoint: string;
  sdcppModel: string;
  sdcppArguments: string;
  cloud: Endpoint;
  /** Ideogram: the address, empty for the service itself, and the rendering quality in place of a model. */
  ideogram: Endpoint;
  width: number;
  height: number;
  steps: number;
  cfg: number;
  negative: string;
  /** Style ids switched on in the studio, in the order they are applied. */
  styles: string[];
  /** Size, steps and CFG last used with a generator and a model. The key is `provider` + separator + model. */
  modelDefaults: Record<string, ModelDefaults>;
  /** Write the prompt into the PNG. */
  embedParameters: boolean;
  /** Empty uses the built-in model. `onnx:`, `comfy:` and `forge:` name another. */
  upscaler: string;
  /** Paint detail back in after enlarging. */
  upscaleRefine: boolean;
  /** How far that pass may move from the enlarged picture, from 0 to 1. */
  upscaleStrength: number;
  /** How the history of the studio is laid out. */
  historyView: HistoryView;
}

export type AppKind = "comfy" | "forge";
export type AppOrigin = "missing" | "ours" | "folder" | "stabilityMatrix";
export type AppState = "missing" | "stopped" | "running" | "foreign";
export type ModelKind =
  | "checkpoints"
  | "loras"
  | "vaes"
  | "embeddings"
  | "controlNet"
  | "upscale"
  | "clips"
  | "diffusion"
  | "clipVision"
  | "interpolation";

/** Every kind of model file, in the order lists show them. */
export const MODEL_KINDS: readonly ModelKind[] = [
  "checkpoints",
  "diffusion",
  "loras",
  "vaes",
  "clips",
  "clipVision",
  "embeddings",
  "controlNet",
  "upscale",
  "interpolation",
];
export type SearchSource = "civitai" | "civarchive" | "huggingface" | "openmodeldb";

export interface ModelLibrary {
  checkpoints: string[];
  loras: string[];
  vaes: string[];
  embeddings: string[];
  controlNet: string[];
  upscale: string[];
  clips: string[];
  diffusion: string[];
  clipVision: string[];
  interpolation: string[];
}

export interface LocalApp {
  home: string;
  origin: AppOrigin;
  release: string;
  bytes: number;
  port: number;
}

export interface LocalApps {
  comfy: LocalApp;
  forge: LocalApp;
  models: ModelLibrary;
  /** The folder chosen for the model files of kits; empty keeps the usual places. */
  kitsHome: string;
  showNsfw: boolean;
}

export interface AppCard {
  kind: AppKind;
  home: string;
  origin: AppOrigin;
  port: number;
  release: string;
  bytes: number;
  state: AppState;
  nvidia: boolean;
  canInstall: boolean;
  /** Folder offered when this card has none yet. */
  suggested: string;
}

/** What one program wrote since its last start. */
export interface AppLog {
  text: string;
  /** The file; empty until a first start. */
  path: string;
  bytes: number;
  /** True when `text` is only the end of the file. */
  cut: boolean;
}

export interface AppsStatus {
  comfy: AppCard;
  forge: AppCard;
  models: ModelLibrary;
  showNsfw: boolean;
  stability: boolean;
  stabilityComfy: string;
  stabilityForge: string;
}

export interface UpdateInfo {
  owned: boolean;
  newer: boolean;
  release: string;
  url: string;
  bytes: number;
  sha256: string;
}

export interface ModelFile {
  fileName: string;
  url: string;
  bytes: number;
  sha256: string;
  format: string;
}

export interface ModelHit {
  source: SearchSource;
  name: string;
  kind: ModelKind;
  fileName: string;
  url: string;
  bytes: number;
  sha256: string;
  baseModel: string;
  previews: string[];
  /** Every file that can be downloaded. The fields above are the one offered first. */
  files?: ModelFile[];
  /** Full path when one of the files is already in a shared folder. */
  installed?: string;
  /** Page of the model on its site. Empty when the catalogue did not name one. */
  page?: string;
}

export interface SearchPage {
  hits: ModelHit[];
  cursor: string;
}

export interface PreviewImage {
  mime: string;
  data: string;
}

export interface AiSettings {
  device: "auto" | "gpu" | "cpu";
  gpu: number;
  threads: number;
  models: { background: string; upscale: string; inpaint: string; faces: string };
  allowCloud: boolean;
  confirmCloud: boolean;
  vision: Endpoint;
  assistant: Endpoint;
  generation: Generation;
  apps: LocalApps;
  /** Prompt fields translate into English before a generation. */
  translatePrompts: boolean;
  /** `local` uses the installed model; `assistant` asks the chat model. */
  translateWith: "local" | "assistant";
}

export type ComponentKind =
  | "runtime"
  | "pdf"
  | "generator"
  | "background"
  | "upscale"
  | "inpaint"
  | "faces"
  | "detector"
  | "translate"
  | "media";

export interface ComponentStatus {
  id: string;
  kind: ComponentKind;
  name: string;
  license: string;
  source: string;
  bytes: number;
  installed: boolean;
  requires: string[];
}

export interface Capabilities {
  runtime: boolean;
  background: boolean;
  upscale: boolean;
  inpaint: boolean;
  faces: boolean;
  generation: boolean;
  vision: boolean;
  assistant: boolean;
  pdf: boolean;
}

export interface Gpu {
  index: number;
  name: string;
  memoryMb: number;
}

export interface Hardware {
  gpus: Gpu[];
  ramMb: number;
  threads: number;
}

export interface Advice {
  useGpu: boolean;
  gpu: number;
  generator: string;
  slowGeneration: boolean;
}

export interface AiStatus {
  capabilities: Capabilities;
  hardware: Hardware;
  advice: Advice;
  settings: AiSettings;
  components: ComponentStatus[];
  generationRemote: boolean;
  visionRemote: boolean;
}

export type ServerKind = "ollama" | "lmStudio" | "llamaCpp" | "comfy" | "forge" | "fooocus";

export type UpscaleEngine = "builtin" | "onnx" | "comfy" | "forge" | "file";
/** What a finished generation tells the user besides its pictures. */
export type UpscaleNotice =
  | ""
  | "needsGenerator"
  | "noPrompt"
  | "refineFailed"
  | "upscaleFailed"
  | "referencesSkipped"
  | "referencesRefused";

export interface Upscaler {
  id: string;
  name: string;
  engine: UpscaleEngine;
  available: boolean;
}

export interface FoundServer {
  kind: ServerKind;
  url: string;
  models: string[];
}

export interface GenerateRequest {
  prompt: string;
  negative: string;
  width: number;
  height: number;
  steps: number;
  cfg: number;
  seed: number | null;
  count: number;
  strength: number;
  /** `none` uses the generator of the settings. */
  provider: GenerationProvider;
  /** Empty uses the model of the settings. */
  model: string;
  styles: string[];
  /** Ignored by a generator that takes none. */
  tuning: Tuning;
  /** ComfyUI template: a name from the library, `builtin`, or empty for the one of the settings. */
  template: string;
  /** Files of pictures that show what the result should look like, at most four. */
  references: string[];
}

/** What a field of a ComfyUI template is filled with. */
export type TemplateRole =
  | "prompt"
  | "negative"
  | "image"
  | "reference"
  | "video"
  | "width"
  | "height"
  | "seed"
  | "steps"
  | "cfg"
  | "model"
  | "length"
  | "fps";

/** Every role, in the order lists show them. */
export const TEMPLATE_ROLES: readonly TemplateRole[] = [
  "prompt",
  "negative",
  "image",
  "reference",
  "video",
  "width",
  "height",
  "seed",
  "steps",
  "cfg",
  "model",
  "length",
  "fps",
];

/** `enhance` takes a clip and no text: it makes the clip sharper or smoother. */
export type TemplateTask = "create" | "edit" | "textVideo" | "imageVideo" | "clipVideo" | "enhance";

/** One field of a template: the input of a node and what goes into it. */
export interface TemplateSlot {
  role: TemplateRole;
  node: string;
  input: string;
}

/** A ComfyUI graph of the library, or the file of the old setting. */
export interface ComfyTemplate {
  id: string;
  name: string;
  origin: "library" | "kit" | "file";
  /** The kit of models that brought it; empty for one the user added. */
  kit: string;
  output: "image" | "video";
  task: TemplateTask;
  roles: TemplateRole[];
  /** How many reference pictures it takes. */
  references: number;
  /** The numbers of its own fields; 0 for a field it lacks. */
  defaults: { width: number; height: number; steps: number; cfg: number; length: number; fps: number };
  path: string;
}

/** A field found in a file, shown before the file is added. */
export interface TemplateCandidate extends TemplateSlot {
  class: string;
  title: string;
  value: string;
}

export interface TemplateDraft {
  name: string;
  output: "image" | "video";
  candidates: TemplateCandidate[];
}

export interface GenerationModel {
  id: string;
  name: string;
}

export interface ModelList {
  models: GenerationModel[];
  selectable: boolean;
}

export interface PictureParameters {
  prompt: string;
  negative: string;
  steps: number;
  cfg: number;
  seed: number;
  width: number;
  height: number;
  model: string;
}

export type GeneratedKind = "create" | "edit" | "outpaint" | "upscale" | "refine" | "video";

/** What a clip is made from. */
export type VideoTask = "text" | "image" | "clip";

/** Where a clip is made. `builtin` is the engine PixelIt installs itself. */
export type VideoSource = "builtin" | "comfy" | "kling" | "luma" | "runway";

/** One request for a clip. */
export interface VideoRequest {
  task: VideoTask;
  source: VideoSource;
  prompt: string;
  negative: string;
  /** The picture a clip starts from. */
  image: string;
  /** The clip to change. */
  clip: string;
  /** Seconds; 0 is the length of the source. */
  duration: number;
  /** Width to height, as `16:9`; empty is the shape of the source. */
  aspect: string;
  resolution: string;
  seed: number | null;
  /** ComfyUI template or model of the engine; empty is the first one for the task. */
  template: string;
}

/** A ComfyUI template or a model of the engine for a video task, with the numbers it has of its own. */
export interface VideoTemplateChoice {
  id: string;
  name: string;
  /** Seconds of the template; 0 when it has no field for the length. */
  duration: number;
  /** The shape nearest to its size; empty when it has no fields for the size. */
  aspect: string;
  negative: boolean;
  /** Lengths the model takes, in seconds; empty for the lengths of the task. */
  durations: number[];
}

/** One task of a video source, with what the form may offer for it. */
export interface VideoTaskChoice {
  task: VideoTask;
  /** What is still needed: the programs of the engine, a kit of models, the permission for services, or a key. Empty when ready. */
  missing: "" | "engine" | "kit" | "cloudOff" | "key";
  durations: number[];
  duration: number;
  /** Empty when the shape follows the picture or the clip. */
  aspects: string[];
  aspect: string;
  resolutions: string[];
  resolution: string;
  seed: boolean;
  negative: boolean;
  /** Longest clip the source changes, in seconds; 0 without a limit. */
  longest: number;
  templates: VideoTemplateChoice[];
  /** The kit that brings what a ComfyUI without a template lacks; empty otherwise. */
  kit: string;
}

/** What local video still needs on this computer. */
export interface VideoSetup {
  /** The build of the engine to install; empty when one is installed. */
  engine: string;
  /** Whether FFmpeg is still to be installed. */
  media: boolean;
  /** The kit of models to install; empty when a model is in place. */
  kit: string;
  kitName: string;
  /** What is left to download. */
  bytes: number;
  /** Whether a clip on this computer is expected to take very long. */
  slow: boolean;
}

/** How a piece of a storyboard comes in after the one before it. */
export type Transition = "cut" | "fade" | "black" | "slide" | "wipe";

/** One piece of a storyboard. */
export interface SequencePiece {
  /** The clip, a full path. */
  file: string;
  /** What happens in the piece. */
  prompt: string;
  /** The part that is kept, in milliseconds; an end of 0 is the end of the clip. */
  startMs: number;
  endMs: number;
  /** The clip whose frame the piece starts from and the moment of that frame; empty for a piece of its own. */
  after: string;
  afterMs: number;
  /** How the piece comes in after the one before it, and how long that takes; a cut takes no time. */
  transition: Transition;
  fadeMs: number;
  /** The piece before changed after this one was made from its frame. */
  stale: boolean;
  /** The file is gone. */
  missing: boolean;
}

/** A storyboard: a longer clip put together from pieces. */
export interface Sequence {
  id: string;
  name: string;
  /** The heroes and the look, added to the prompt of every piece. */
  scene: string;
  pieces: SequencePiece[];
  /** The clip the pieces were last joined into; empty before the first join. */
  built: string;
  /** What that clip was joined from, as the core tells it; handed back unchanged. */
  joined: string;
  /** The joined clip is in place and shows the pieces as they are now. */
  fresh: boolean;
}

/** What a continuation of a clip starts from. */
export interface VideoContinuation {
  /** The last frame of the clip, a PNG file. */
  frame: string;
  /** The storyboard or the clip that is continued. */
  name: string;
  /** What happened in the piece the frame comes from: the text the next piece starts with. */
  prompt: string;
  /** The request of the piece the frame comes from, when the history has it. */
  record: GeneratedRecord | null;
  /** The storyboard the next piece goes to: the one the clip ends, or a new one that starts with the clip. */
  sequence: Sequence;
}

/** What makes a clip better: the upscaler of PixelIt or the templates of the ComfyUI kit. */
export type EnhanceWay = "builtin" | "comfy";

export interface EnhanceRequest {
  file: string;
  /** Twice the size, with the detail drawn in. */
  sharp: boolean;
  /** Twice the frames a second. */
  smooth: boolean;
  way: EnhanceWay;
}

/** What is in place for making clips better. */
export interface EnhanceChoice {
  /** Components the built-in sharpness still needs. */
  needs: string[];
  needsBytes: number;
  /** Whether the ComfyUI kit is in place. */
  comfy: boolean;
  /** Whether ComfyUI runs on another computer. */
  remote: boolean;
}

export interface VideoSourceChoice {
  source: VideoSource;
  name: string;
  /** A request leaves this computer. */
  remote: boolean;
  /** The host a key is kept for; empty for ComfyUI. */
  host: string;
  tasks: VideoTaskChoice[];
}

export interface GeneratedPicture {
  file: string;
  seed: number;
  favorite: boolean;
  width: number;
  height: number;
}

/** One request and the pictures it produced. `file` is a full path. */
export interface GeneratedRecord {
  id: string;
  created: number;
  prompt: string;
  negative: string;
  styles: string[];
  finalPrompt: string;
  finalNegative: string;
  provider: GenerationProvider;
  model: string;
  width: number;
  height: number;
  steps: number;
  cfg: number;
  strength: number;
  source: string;
  kind: GeneratedKind;
  pictures: GeneratedPicture[];
  tuning: Tuning;
  /** The ComfyUI template that ran; empty for the built-in graph. Absent in old records. */
  template?: string;
  /** The reference pictures of the request. Absent in old records. */
  references?: string[];
  /** What a clip was made from; empty for a picture. Absent in old records. */
  task?: VideoTask | "";
  /**
   * Where a clip was made. `trim` is a part cut out of another clip, `join`
   * the clip of a storyboard, `enhance` a clip made sharper or smoother.
   */
  service?: VideoSource | "trim" | "join" | "enhance" | "";
  /** Seconds a clip was asked for; 0 when the source decided. */
  duration?: number;
  aspect?: string;
  resolution?: string;
  /** What the run left out or did otherwise. Absent when there is nothing to tell. */
  notice?: UpscaleNotice;
}

export interface Style {
  id: string;
  name: string;
  prompt: string;
  negative: string;
  builtin: boolean;
}

export interface Expand {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

export interface GeneratePreview {
  index: number;
  count: number;
  step: number;
  steps: number;
  image: string | null;
}

export type VisionTask = "describe" | "altText" | "tags" | "name" | "ocr";

export interface VisionAnswer {
  path: string;
  text: string;
  applied: boolean;
}

export interface VisionResult {
  answers: Array<{ source: string; answer?: VisionAnswer; error?: AppError }>;
}

// Assistant and MCP

export interface ToolCall {
  id: string;
  name: string;
  arguments: unknown;
}

export interface ChatMessage {
  role: "system" | "user" | "assistant" | "tool";
  content: string;
  toolCalls: ToolCall[];
  toolCallId: string;
}

export interface Chat {
  id: string;
  title: string;
  updated: number;
  messages: ChatMessage[];
}

export interface ChatSummary {
  id: string;
  title: string;
  updated: number;
}

export type ChatEvent =
  | { type: "message"; message: ChatMessage }
  | { type: "toolStart"; call: ToolCall }
  | { type: "toolEnd"; id: string; ok: boolean; result: unknown };

export type Permission = "allow" | "ask" | "deny";

export interface ServerConfig {
  id: string;
  name: string;
  enabled: boolean;
  transport: "stdio" | "http";
  command: string;
  args: string[];
  env: Record<string, string>;
  url: string;
  defaultPermission: Permission;
  tools: Record<string, Permission>;
}

export interface ServerStatus {
  id: string;
  connected: boolean;
  server: string;
  error: AppError | null;
  tools: Array<{ name: string; description: string; permission: Permission }>;
}
