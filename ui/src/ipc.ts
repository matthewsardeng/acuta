export interface RectPx {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface DisplayRefreshRate {
  num: number;
  den: number;
}

export interface DisplayInfo {
  id: string;
  friendly_name: string;
  hmonitor: number;
  adapter_luid: [number, number];
  is_primary: boolean;
  bounds_px: RectPx;
  work_area_px: RectPx;
  dpi: number;
  dpi_scale: number;
  refresh_hz: DisplayRefreshRate;
  supported_hz: DisplayRefreshRate[];
  hdr_active: boolean;
}

export interface WindowInfo {
  hwnd: number;
  title: string;
  process_name: string;
  pid: number;
  bounds_px: RectPx;
  monitor_id: string | null;
  is_minimized: boolean;
}

export interface AudioDeviceInfo {
  id: string;
  name: string;
  is_default: boolean;
}

export interface CaptureSourcesSnapshot {
  displays: DisplayInfo[];
  windows: WindowInfo[];
  mic_devices: AudioDeviceInfo[];
  system_devices: AudioDeviceInfo[];
}

export interface EncoderProfileSummary {
  ready: boolean;
  best_standard_backend: string | null;
  best_standard_fps_1080p: number | null;
  pristine_available: boolean;
}

export interface AppSettings {
  global_hotkey: string;
  countdown_seconds: number;
  recordings_dir: string;
  show_debug_stats: boolean;
  first_run_completed?: boolean;
}

export interface FirstRunGuidance {
  mic_device_count: number;
  is_elevated: boolean;
  ffmpeg_ready: boolean;
  updater_configured: boolean;
  license_spdx: string;
  app_version: string;
}

export interface UpdateCheckResult {
  configured: boolean;
  available: boolean;
  version?: string;
  message: string;
}

export interface SettingsResponse {
  settings: AppSettings;
  hotkey_error?: string;
}

export type NoticeSeverity = "info" | "warning" | "critical";
export type PreflightNoticeKind =
  | "disk_low"
  | "disk_critical"
  | "hdr_sdr_tonemap"
  | "elevated_window"
  | "drm_protected"
  | "throughput_exceeded";

export interface PreflightNotice {
  kind: PreflightNoticeKind;
  severity: NoticeSeverity;
  message: string;
  action_hint?: string;
}

export interface ThroughputAdvisory {
  sustainable: boolean;
  estimated_max_fps: number;
  suggested_fps_cap: number | null;
  warning: string | null;
}

export interface DiskSpaceStatus {
  free_bytes: number;
  estimated_mb_per_min: number;
  estimated_minutes_remaining: number;
  severity: "ok" | "warning" | "critical";
}

export interface PreflightReport {
  disk: DiskSpaceStatus;
  throughput?: ThroughputAdvisory;
  notices: PreflightNotice[];
  can_start: boolean;
}

export type StartTargetRequest =
  | { kind: "display"; display_id: string }
  | { kind: "window"; hwnd: number }
  | { kind: "region"; rect_px: RectPx };

export interface StartRecordingRequest {
  target: StartTargetRequest;
  fps_cap: number | null;
  record_mic: boolean;
  record_system: boolean;
  quality_mode?: "standard" | "pristine";
  include_cursor_for_debug?: boolean;
}

export type RecordingPhase = "idle" | "recording" | "paused";

export interface LiveDiagnostics {
  delivered_fps: number;
  target_fps: number;
  encode_latency_ms: number;
  avg_encode_latency_ms: number;
  p95_encode_latency_ms: number;
  max_encode_latency_ms: number;
  frames_received: number;
  frames_encoded: number;
  capture_dropped_frames: number;
  encoder_dropped_frames: number;
  total_dropped_frames: number;
  fragments_flushed: number;
  bytes_written: number;
  backend: string;
  zero_copy_d3d11: boolean;
}

export interface RecordingStatusPayload {
  phase: RecordingPhase;
  elapsed_ms: number;
  segment_count: number;
  folder?: string;
  auto_stop_reason?: string;
  diagnostics?: LiveDiagnostics;
}

export interface RecordingSegment {
  start_us: number;
  end_us: number;
}

export interface CompletedRecording {
  folder: string;
  manifest_path: string;
  video_path: string;
  telemetry_path?: string;
  segments: RecordingSegment[];
  active_duration_ms: number;
  frames_encoded: number;
  dropped_frames: number;
  audio_tracks: number;
  stop_reason?: string;
}

export type CaptureTargetKind = "display" | "window" | "region";
export type MouseButton = "left" | "right" | "middle" | "x1" | "x2";
export type ButtonAction = "down" | "up";
export type PointerGestureKind = "click" | "drag";
export type WindowState = "normal" | "minimized" | "maximized" | "unknown";

export interface RecordingFolderSummary {
  folder: string;
  name: string;
  active_duration_ms: number;
  has_video: boolean;
  has_telemetry: boolean;
  target_kind?: CaptureTargetKind;
  width: number;
  height: number;
}

export interface ManifestMonitor {
  id: string;
  bounds_px: RectPx;
  dpi_scale: number;
  refresh_hz: DisplayRefreshRate;
  supported_hz: number[];
}

export interface ManifestWindow {
  hwnd_token: string;
  title: string;
  process: string;
}

export interface CaptureTargetManifest {
  kind: CaptureTargetKind;
  monitor?: ManifestMonitor;
  window?: ManifestWindow;
  crop_rect_px?: RectPx;
  output_size_px: { width: number; height: number };
}

export interface RecordingManifestData {
  schema_version: number;
  qpc_freq: number;
  t0_qpc: number;
  segments: RecordingSegment[];
  target?: CaptureTargetManifest;
  video?: {
    file: string;
    codec: string;
    chroma: string;
    width: number;
    height: number;
    fps_cap?: number;
    vfr: boolean;
    color_space: string;
    dropped_frames: number;
  };
}

export interface CursorShapeDef {
  id: number;
  hash: string;
  hotspot_x: number;
  hotspot_y: number;
  w: number;
  h: number;
  system_kind?: string;
  png_file?: string;
}

export interface TimedButton {
  t_us: number;
  x: number;
  y: number;
  button: MouseButton;
  action: ButtonAction;
}

export interface DerivedGesture {
  kind: PointerGestureKind;
  button: MouseButton;
  down_t_us: number;
  up_t_us?: number;
  down_x: number;
  down_y: number;
  up_x: number;
  up_y: number;
}

export interface TimedCursorShape {
  t_us: number;
  shape_id: number;
  visible: boolean;
}

export interface TimedWindowBounds {
  t_us: number;
  bounds: {
    window_id: number;
    rect_px: RectPx;
    is_foreground: boolean;
    state: WindowState;
  };
}

export interface TimedFocusRect {
  t_us: number;
  focus: {
    rect_px: RectPx;
    uia_control_type: string;
  };
}

export interface TimedCaretRect {
  t_us: number;
  caret: {
    rect_px: RectPx;
  };
}

export interface TimedMarker {
  t_us: number;
  marker: {
    kind: string;
    metadata?: Record<string, unknown>;
  };
}

export interface TelemetryTimelineData {
  qpc_freq: number;
  t0_qpc: number;
  duration_us: number;
  move_t_us: number[];
  move_x: number[];
  move_y: number[];
  buttons: TimedButton[];
  derived_gestures: DerivedGesture[];
  cursor_shapes: TimedCursorShape[];
  cursor_shape_defs: Record<string, CursorShapeDef>;
  window_bounds: TimedWindowBounds[];
  focus_rects: TimedFocusRect[];
  caret_rects: TimedCaretRect[];
  markers: TimedMarker[];
  heartbeats_count: number;
  unknown_records_skipped: number;
  recovered_cleanly: boolean;
}

export interface TelemetryDebugSession {
  folder: string;
  media_url: string | null;
  has_telemetry: boolean;
  frame_rate_hint: number;
  manifest: RecordingManifestData;
  timeline: TelemetryTimelineData;
  cursor_bitmap_urls?: Record<string, string>;
}

export interface EditRange {
  src_in_us: number;
  src_out_us: number;
}

export type CursorRenderer = "vector" | "bitmap";

export interface SpringSettings {
  stiffness: number;
  damping: number;
}

export interface IdleHideSettings {
  enabled: boolean;
  after_ms: number;
  fade_ms: number;
}

export interface RippleSettings {
  enabled: boolean;
  radius: number;
  duration_ms: number;
  opacity: number;
}

export interface CursorSettings {
  renderer: CursorRenderer;
  size: number;
  spring: SpringSettings;
  idle_hide: IdleHideSettings;
  ripple: RippleSettings;
}

export interface AutoZoomTriggers {
  click: boolean;
  focus: boolean;
  caret: boolean;
}

export type EasingCurve =
  | "linear"
  | "ease_in"
  | "ease_out"
  | "ease_in_out"
  | "cubic_out"
  | "spring"
  | "unknown";

export interface ZoomEase {
  duration_ms: number;
  curve: EasingCurve;
}

export interface AutoZoomSettings {
  enabled: boolean;
  triggers: AutoZoomTriggers;
  scale: number;
  hold_ms: number;
  min_gap_ms: number;
  ease_in: ZoomEase;
  ease_out: ZoomEase;
  allow_upscaling: boolean;
}

export type ZoomSegmentOrigin = "auto" | "manual";

export type ZoomTarget =
  | { kind: "follow_cursor"; dead_zone: number }
  | { kind: "fixed_rect"; rect: RectPx };

export interface ZoomSegment {
  id: string;
  origin: ZoomSegmentOrigin;
  edited: boolean;
  start_us: number;
  end_us: number;
  scale: number;
  target: ZoomTarget;
  ease_in: ZoomEase;
  ease_out: ZoomEase;
}

export interface ZoomSettings {
  auto: AutoZoomSettings;
  segments: ZoomSegment[];
}

export interface GradientStop {
  offset: number;
  color: string;
}

export type FrameBackground =
  | { kind: "solid"; color: string }
  | { kind: "gradient"; angle_deg: number; stops: GradientStop[] }
  | { kind: "image"; path: string };

export interface ShadowSettings {
  blur: number;
  opacity: number;
  offset_y: number;
}

export interface FrameSettings {
  background: FrameBackground;
  padding_px: number;
  corner_radius_px: number;
  shadow: ShadowSettings;
}

export interface SystemAudioSettings {
  volume: number;
  muted: boolean;
}

export interface MicAudioSettings {
  volume: number;
  muted: boolean;
  denoise_rnnoise: boolean;
}

export interface AudioTracksSettings {
  system: SystemAudioSettings;
  mic: MicAudioSettings;
}

export interface AudioProjectSettings {
  tracks: AudioTracksSettings;
}

export interface ExportSettings {
  preset: string;
  resolution: { width: number; height: number };
  fps: number;
  codec: string;
  quality: number;
}

export interface ProjectFile {
  schema_version: number;
  recording_path: string;
  edits: EditRange[];
  cursor: CursorSettings;
  zoom: ZoomSettings;
  frame: FrameSettings;
  audio: AudioProjectSettings;
  export: ExportSettings;
}

export interface ProjectSummary {
  project_path: string;
  recording_path: string;
  name: string;
  edit_count: number;
  zoom_segment_count: number;
}

export interface EditorProjectWorkspace {
  project_path: string;
  recording_folder: string;
  media_url: string | null;
  frame_rate_hint: number;
  duration_us: number;
  click_timestamps_us?: number[];
  manifest: RecordingManifestData;
  project: ProjectFile;
  created_new: boolean;
}

export type ProxyStatusPayload =
  | { state: "idle" }
  | { state: "generating" }
  | { state: "ready"; proxy_path: string }
  | { state: "failed"; error: string };

export interface ProxyStatusEvent {
  recording_folder: string;
  status: ProxyStatusPayload;
}

export interface PreviewSampleMeta {
  index: number;
  pts_us: number;
  duration_us: number;
  is_keyframe: boolean;
  keyframe_index: number;
}

export interface PreviewAudioTrack {
  kind: "system" | "mic";
  url: string;
  sample_rate: number;
  channels: number;
  start_us: number;
}

export interface PreviewIndexPayload {
  recording_folder: string;
  is_proxy: boolean;
  proxy_status: ProxyStatusPayload;
  codec: string;
  description_b64: string;
  width: number;
  height: number;
  duration_us: number;
  frame_rate_hint: number;
  samples_base_url: string;
  sample_count: number;
  samples: PreviewSampleMeta[];
  audio_tracks: PreviewAudioTrack[];
}

export type ExportJobPhase =
  | "idle"
  | "running"
  | "cancelling"
  | "completed"
  | "cancelled"
  | "failed";

export interface StartExportRequest {
  recording_folder: string;
  project: ProjectFile;
  preset: string;
  output_width?: number;
  output_height?: number;
  fps?: number;
  quality?: number;
  gif_max_width?: number;
  file_name?: string;
}

export interface ExportJobStatus {
  job_id: number;
  phase: ExportJobPhase;
  recording_folder: string;
  output_path: string;
  output_dir: string;
  file_name: string;
  preset: string;
  preset_label: string;
  width: number;
  height: number;
  fps: number;
  frames_rendered: number;
  frames_encoded: number;
  total_frames: number;
  progress_pct: number;
  elapsed_ms: number;
  eta_ms: number | null;
  bytes_written: number | null;
  has_audio: boolean;
  audio_rnnoise_applied: boolean;
  error?: string;
}

interface TauriGlobal {
  core?: {
    invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  };
  event?: {
    listen: <T>(
      event: string,
      handler: (ev: { payload: T }) => void,
    ) => Promise<() => void>;
  };
}

interface TauriInternals {
  invoke?: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

function getTauriGlobal(): TauriGlobal | undefined {
  if (typeof window === "undefined") return undefined;
  return (window as unknown as { __TAURI__?: TauriGlobal }).__TAURI__;
}

function getTauriInternals(): TauriInternals | undefined {
  if (typeof window === "undefined") return undefined;
  return (window as unknown as { __TAURI_INTERNALS__?: TauriInternals })
    .__TAURI_INTERNALS__;
}

export function isTauriRuntime(): boolean {
  return Boolean(getTauriGlobal()?.core?.invoke || getTauriInternals()?.invoke);
}

export async function invokeCommand<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T> {
  const fn = getTauriGlobal()?.core?.invoke ?? getTauriInternals()?.invoke;
  if (!fn) {
    throw new Error(`Tauri runtime unavailable for command '${cmd}'`);
  }
  return fn<T>(cmd, args);
}

export async function listenEvent<T>(
  event: string,
  handler: (payload: T) => void,
): Promise<() => void> {
  const listen = getTauriGlobal()?.event?.listen;
  if (!listen) {
    return () => {};
  }
  return listen<T>(event, (ev) => handler(ev.payload));
}

export const PREVIEW_FALLBACK_SOURCES: CaptureSourcesSnapshot = {
  displays: [
    {
      id: "\\\\.\\DISPLAY1",
      friendly_name: "Primary Display",
      hmonitor: 1,
      adapter_luid: [0, 1],
      is_primary: true,
      bounds_px: { x: 0, y: 0, width: 2560, height: 1440 },
      work_area_px: { x: 0, y: 0, width: 2560, height: 1400 },
      dpi: 144,
      dpi_scale: 1.5,
      refresh_hz: { num: 165000, den: 1000 },
      supported_hz: [
        { num: 60000, den: 1000 },
        { num: 120000, den: 1000 },
        { num: 144000, den: 1000 },
        { num: 165000, den: 1000 },
      ],
      hdr_active: false,
    },
  ],
  windows: [
    {
      hwnd: 1001,
      title: "Recorder — Visual Studio Code",
      process_name: "Code.exe",
      pid: 4000,
      bounds_px: { x: 120, y: 80, width: 1920, height: 1080 },
      monitor_id: "\\\\.\\DISPLAY1",
      is_minimized: false,
    },
  ],
  mic_devices: [{ id: "default-mic", name: "Microphone", is_default: true }],
  system_devices: [{ id: "default-sys", name: "Speakers", is_default: true }],
};
