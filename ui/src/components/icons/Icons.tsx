import type { Component, JSX } from "solid-js";
import "./icons.css";

export type IconName =
  | "record"
  | "stop"
  | "pause"
  | "display"
  | "window"
  | "region"
  | "mic"
  | "speaker"
  | "cut"
  | "trim"
  | "zoom-in"
  | "zoom-out"
  | "magnet"
  | "undo"
  | "redo"
  | "play"
  | "export";

export interface IconProps {
  size?: 20 | 24;

  active?: boolean;

  muted?: boolean;

  label?: string;
  class?: string;
}

interface IconSvgProps extends IconProps {
  name: IconName;
  children: JSX.Element;
}

const IconSvg: Component<IconSvgProps> = (props) => {
  const size = () => props.size ?? 20;
  const classes = () =>
    props.class
      ? `rec-icon rec-icon--${props.name} ${props.class}`
      : `rec-icon rec-icon--${props.name}`;

  return (
    <svg
      width={size()}
      height={size()}
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      stroke-width={1.5}
      stroke-linecap="round"
      stroke-linejoin="round"
      class={classes()}
      data-icon={props.name}
      data-active={props.active ? "true" : undefined}
      data-muted={props.muted ? "true" : undefined}
      role={props.label ? "img" : undefined}
      aria-label={props.label}
      aria-hidden={props.label ? undefined : "true"}
    >
      {props.label ? <title>{props.label}</title> : null}
      {props.children}
    </svg>
  );
};

export const RecordIcon: Component<IconProps> = (props) => (
  <IconSvg name="record" {...props}>
    <circle class="rec-icon__ring" cx="10" cy="10" r="7.25" />
    <circle
      class="rec-icon__core"
      cx="10"
      cy="10"
      r="3.75"
      fill="currentColor"
      stroke="none"
    />
  </IconSvg>
);

export const StopIcon: Component<IconProps> = (props) => (
  <IconSvg name="stop" {...props}>
    <rect
      class="rec-icon__body"
      x="4.5"
      y="4.5"
      width="11"
      height="11"
      rx="2.25"
      fill="currentColor"
      stroke="none"
    />
  </IconSvg>
);

export const PauseIcon: Component<IconProps> = (props) => (
  <IconSvg name="pause" {...props}>
    <rect
      class="rec-icon__bar-left"
      x="5.5"
      y="4.25"
      width="3"
      height="11.5"
      rx="1.25"
      fill="currentColor"
      stroke="none"
    />
    <rect
      class="rec-icon__bar-right"
      x="11.5"
      y="4.25"
      width="3"
      height="11.5"
      rx="1.25"
      fill="currentColor"
      stroke="none"
    />
  </IconSvg>
);

export const DisplayIcon: Component<IconProps> = (props) => (
  <IconSvg name="display" {...props}>
    <rect
      class="rec-icon__screen"
      x="2.5"
      y="3.5"
      width="15"
      height="10.25"
      rx="1.75"
    />
    <path d="M10 13.75v3" />
    <path d="M7 16.75h6" />
  </IconSvg>
);

export const WindowIcon: Component<IconProps> = (props) => (
  <IconSvg name="window" {...props}>
    <rect x="2.5" y="3.5" width="15" height="13" rx="2" />
    <path d="M2.5 7.5h15" />
    <g class="rec-icon__dots" fill="currentColor" stroke="none">
      <circle cx="5.25" cy="5.5" r="0.7" />
      <circle cx="7.75" cy="5.5" r="0.7" />
    </g>
  </IconSvg>
);

export const RegionIcon: Component<IconProps> = (props) => (
  <IconSvg name="region" {...props}>
    <path class="rec-icon__tl" d="M3.25 7.25V4.75a1.5 1.5 0 0 1 1.5-1.5h2.5" />
    <path class="rec-icon__tr" d="M12.75 3.25h2.5a1.5 1.5 0 0 1 1.5 1.5v2.5" />
    <path
      class="rec-icon__bl"
      d="M7.25 16.75h-2.5a1.5 1.5 0 0 1-1.5-1.5v-2.5"
    />
    <path
      class="rec-icon__br"
      d="M16.75 12.75v2.5a1.5 1.5 0 0 1-1.5 1.5h-2.5"
    />
    <circle cx="10" cy="10" r="1" fill="currentColor" stroke="none" />
  </IconSvg>
);

export const MicIcon: Component<IconProps> = (props) => (
  <IconSvg name="mic" {...props}>
    <rect
      class="rec-icon__capsule"
      x="7.5"
      y="2.75"
      width="5"
      height="8"
      rx="2.5"
    />
    <path class="rec-icon__cradle" d="M5 9.75a5 5 0 0 0 10 0" />
    <path d="M10 14.75v2.5" />
    <path d="M7.25 17.25h5.5" />
    <path class="rec-icon__slash" d="M3.5 3.5L16.5 16.5" />
  </IconSvg>
);

export const SpeakerIcon: Component<IconProps> = (props) => (
  <IconSvg name="speaker" {...props}>
    <path
      class="rec-icon__cone"
      d="M3.5 7.75h2.5L9.75 4.5v11L6 12.25H3.5a1 1 0 0 1-1-1v-2.5a1 1 0 0 1 1-1z"
    />
    <path class="rec-icon__wave-inner" d="M12.75 7.75a3.25 3.25 0 0 1 0 4.5" />
    <path class="rec-icon__wave-outer" d="M15 5.75a6 6 0 0 1 0 8.5" />
    <path class="rec-icon__slash" d="M3.5 3.5L16.5 16.5" />
  </IconSvg>
);

export const CutIcon: Component<IconProps> = (props) => (
  <IconSvg name="cut" {...props}>
    <circle cx="5.75" cy="6.25" r="2.25" />
    <circle cx="5.75" cy="13.75" r="2.25" />
    <path class="rec-icon__blade-top" d="M7.6 7.5L16.5 14" />
    <path class="rec-icon__blade-bottom" d="M7.6 12.5L16.5 6" />
  </IconSvg>
);

export const TrimIcon: Component<IconProps> = (props) => (
  <IconSvg name="trim" {...props}>
    <path
      class="rec-icon__bracket-left"
      d="M5.75 4.25h-1.5a1 1 0 0 0-1 1v9.5a1 1 0 0 0 1 1h1.5"
    />
    <path
      class="rec-icon__bracket-right"
      d="M14.25 4.25h1.5a1 1 0 0 1 1 1v9.5a1 1 0 0 1-1 1h-1.5"
    />
    <path class="rec-icon__clip-bar" d="M7.5 10h5" />
    <path class="rec-icon__clip-bar" d="M10 6.5v7" />
  </IconSvg>
);

export const ZoomInIcon: Component<IconProps> = (props) => (
  <IconSvg name="zoom-in" {...props}>
    <g class="rec-icon__lens">
      <circle cx="9" cy="9" r="5.5" />
      <path class="rec-icon__plus" d="M9 6.75v4.5M6.75 9h4.5" />
    </g>
    <path d="M13.25 13.25L16.75 16.75" />
  </IconSvg>
);

export const ZoomOutIcon: Component<IconProps> = (props) => (
  <IconSvg name="zoom-out" {...props}>
    <g class="rec-icon__lens">
      <circle cx="9" cy="9" r="5.5" />
      <path class="rec-icon__minus" d="M6.75 9h4.5" />
    </g>
    <path d="M13.25 13.25L16.75 16.75" />
  </IconSvg>
);

export const MagnetIcon: Component<IconProps> = (props) => (
  <IconSvg name="magnet" {...props}>
    <path
      class="rec-icon__magnet-body"
      d="M5.25 5.25v5a4.75 4.75 0 0 0 9.5 0v-5"
    />
    <g class="rec-icon__poles">
      <path d="M4 5.25h2.5" />
      <path d="M13.5 5.25H16" />
      <path d="M5.25 8.25h2.25" />
      <path d="M12.5 8.25h2.25" />
    </g>
  </IconSvg>
);

export const UndoIcon: Component<IconProps> = (props) => (
  <IconSvg name="undo" {...props}>
    <g class="rec-icon__arc">
      <path d="M7 5L3.75 8.25L7 11.5" />
      <path d="M4.25 8.25H12a4.25 4.25 0 1 1 0 8.5H9" />
    </g>
  </IconSvg>
);

export const RedoIcon: Component<IconProps> = (props) => (
  <IconSvg name="redo" {...props}>
    <g class="rec-icon__arc">
      <path d="M13 5l3.25 3.25L13 11.5" />
      <path d="M15.75 8.25H8a4.25 4.25 0 1 0 0 8.5h3" />
    </g>
  </IconSvg>
);

export const PlayIcon: Component<IconProps> = (props) => (
  <IconSvg name="play" {...props}>
    <path
      class="rec-icon__triangle"
      d="M6.5 4.75L15.25 10L6.5 15.25V4.75Z"
      fill="currentColor"
    />
  </IconSvg>
);

export const ExportIcon: Component<IconProps> = (props) => (
  <IconSvg name="export" {...props}>
    <g class="rec-icon__arrow">
      <path d="M10 12.75V4" />
      <path d="M6.75 7.25L10 4l3.25 3.25" />
    </g>
    <path d="M3.75 12.5v2.25a1.5 1.5 0 0 0 1.5 1.5h9.5a1.5 1.5 0 0 0 1.5-1.5V12.5" />
  </IconSvg>
);

export const ICON_COMPONENTS: Record<IconName, Component<IconProps>> = {
  record: RecordIcon,
  stop: StopIcon,
  pause: PauseIcon,
  display: DisplayIcon,
  window: WindowIcon,
  region: RegionIcon,
  mic: MicIcon,
  speaker: SpeakerIcon,
  cut: CutIcon,
  trim: TrimIcon,
  "zoom-in": ZoomInIcon,
  "zoom-out": ZoomOutIcon,
  magnet: MagnetIcon,
  undo: UndoIcon,
  redo: RedoIcon,
  play: PlayIcon,
  export: ExportIcon,
};

export const ICON_NAMES = Object.keys(ICON_COMPONENTS) as Array<IconName>;
