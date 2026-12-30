import { translate, type Locale } from "./i18n";
import type { DeviceBrief } from "./types";

export type DeviceSourceKind = "device_capture" | "device_loopback";

export function sourceKindForDevice(device: DeviceBrief): DeviceSourceKind {
  return device.flow === "capture" ? "device_capture" : "device_loopback";
}

export function isDeviceSelectable(device: DeviceBrief): boolean {
  const expectedCompatibility =
    device.flow === "capture" ? "capture_ready" : "render_ready";
  return device.status === "active" && device.compatibility === expectedCompatibility;
}

export function deviceAvailabilityLabel(
  device: DeviceBrief,
  locale: Locale = "zh-CN",
): string {
  if (device.status !== "active") {
    const key =
      device.status === "unavailable"
        ? "deviceStatus.unavailable"
        : device.status === "unsupported"
          ? "deviceStatus.unsupported"
          : "deviceStatus.error";
    return translate(locale, key);
  }
  if (device.compatibility === "unsupported") {
    return translate(locale, "common.incompatible");
  }
  return translate(locale, "common.available");
}
