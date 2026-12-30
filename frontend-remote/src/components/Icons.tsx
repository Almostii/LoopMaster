import type { SVGProps } from "react";

type IconProps = SVGProps<SVGSVGElement>;

function baseProps(props: IconProps): SVGProps<SVGSVGElement> {
  return {
    width: 18,
    height: 18,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.75,
    strokeLinecap: "round",
    strokeLinejoin: "round",
    "aria-hidden": true,
    ...props,
  };
}

export function MicIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5 11a7 7 0 0 0 14 0" />
      <path d="M12 18v3" />
      <path d="M8.5 21h7" />
    </svg>
  );
}

export function AppWindowIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <rect x="3" y="4" width="18" height="16" rx="3" />
      <path d="M3 9h18" />
      <path d="M7.5 6.5h.01" />
      <path d="M10.5 6.5h.01" />
    </svg>
  );
}

export function LoopbackIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <path d="M11 5L6 9H3v6h3l5 4V5z" />
      <path d="M15.5 8.5a5 5 0 0 1 0 7" />
      <path d="M18.5 5.5a9 9 0 0 1 0 13" />
    </svg>
  );
}

export function NetworkNodeIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <circle cx="12" cy="12" r="2.2" />
      <path d="M16.2 7.8a6 6 0 0 1 0 8.4" />
      <path d="M7.8 16.2a6 6 0 0 1 0-8.4" />
      <path d="M19.1 4.9a10 10 0 0 1 0 14.2" />
      <path d="M4.9 19.1a10 10 0 0 1 0-14.2" />
    </svg>
  );
}

export function OutputDeviceIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <rect x="4" y="3" width="16" height="18" rx="3" />
      <circle cx="12" cy="14" r="3.5" />
      <circle cx="12" cy="7.5" r="1.2" />
    </svg>
  );
}

export function BusSlidersIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <path d="M4 7h10" />
      <path d="M18 7h2" />
      <circle cx="16" cy="7" r="2" />
      <path d="M4 17h4" />
      <path d="M12 17h8" />
      <circle cx="10" cy="17" r="2" />
    </svg>
  );
}

export function HeadphonesIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <path d="M4 14v-2a8 8 0 0 1 16 0v2" />
      <rect x="3" y="13" width="4" height="7" rx="2" />
      <rect x="17" y="13" width="4" height="7" rx="2" />
    </svg>
  );
}

export function VolumeOffIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <path d="M11 5L6 9H3v6h3l5 4V5z" />
      <path d="M21 9l-6 6" />
      <path d="M15 9l6 6" />
    </svg>
  );
}

export function VolumeOnIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <path d="M11 5L6 9H3v6h3l5 4V5z" />
      <path d="M15.5 9a4 4 0 0 1 0 6" />
    </svg>
  );
}

export function SunIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2.5v2" />
      <path d="M12 19.5v2" />
      <path d="M4.6 4.6l1.4 1.4" />
      <path d="M18 18l1.4 1.4" />
      <path d="M2.5 12h2" />
      <path d="M19.5 12h2" />
      <path d="M4.6 19.4l1.4-1.4" />
      <path d="M18 6l1.4-1.4" />
    </svg>
  );
}

export function MoonIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <path d="M20.5 14.5A8.5 8.5 0 1 1 9.5 3.5a6.8 6.8 0 0 0 11 11z" />
    </svg>
  );
}

export function RefreshIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <path d="M20 11a8 8 0 0 0-14.3-4.9L4 8" />
      <path d="M4 3v5h5" />
      <path d="M4 13a8 8 0 0 0 14.3 4.9L20 16" />
      <path d="M20 21v-5h-5" />
    </svg>
  );
}

export function WifiOffIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <path d="M2 2l20 20" />
      <path d="M8.5 16.5a5 5 0 0 1 7 0" />
      <path d="M5 12.8a10 10 0 0 1 5.2-2.6" />
      <path d="M14.3 10.4A10 10 0 0 1 19 12.8" />
      <path d="M2 8.8a15 15 0 0 1 4.2-2.6" />
      <path d="M10.7 5.1A15 15 0 0 1 22 8.8" />
      <circle cx="12" cy="19.5" r="0.8" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function ChevronDownIcon(props: IconProps) {
  return (
    <svg {...baseProps(props)}>
      <path d="M6 9l6 6 6-6" />
    </svg>
  );
}

import {
  remoteTranslate,
  type RemoteLocale,
  type RemoteMessageKey,
} from "../lib/i18n";

export function sourceKindLabel(kind: string, locale: RemoteLocale = "zh-CN"): string {
  const key = (
    kind === "device_capture" ||
    kind === "process_loopback" ||
    kind === "device_loopback" ||
    kind === "vban"
      ? `kind.source.${kind}`
      : "kind.source.default"
  ) as RemoteMessageKey;
  return remoteTranslate(locale, key);
}

export function sinkKindLabel(kind: string, locale: RemoteLocale = "zh-CN"): string {
  return remoteTranslate(
    locale,
    kind === "vban" ? "kind.sink.vban" : "kind.sink.device",
  );
}

export function SourceKindIcon({ kind, className }: { kind: string; className?: string }) {
  switch (kind) {
    case "device_capture":
      return <MicIcon className={className} />;
    case "process_loopback":
      return <AppWindowIcon className={className} />;
    case "device_loopback":
      return <LoopbackIcon className={className} />;
    case "vban":
      return <NetworkNodeIcon className={className} />;
    default:
      return <LoopbackIcon className={className} />;
  }
}

export function SinkKindIcon({ kind, className }: { kind: string; className?: string }) {
  switch (kind) {
    case "vban":
      return <NetworkNodeIcon className={className} />;
    case "device":
      return <OutputDeviceIcon className={className} />;
    default:
      return <OutputDeviceIcon className={className} />;
  }
}
