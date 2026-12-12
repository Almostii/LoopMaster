import { describe, expect, it } from "vitest";
import {
  CHANNEL_MAP_PRESET_PAIRS,
  detectChannelMapPreset,
  pickDefaultLanIp,
} from "./lib";

describe("pickDefaultLanIp", () => {
  it("优先选择 192.168.x.x 物理局域网地址而非 10/172 虚拟网卡", () => {
    expect(
      pickDefaultLanIp(["10.10.10.1", "172.30.192.1", "192.168.21.12", "172.20.0.1"]),
    ).toBe("192.168.21.12");
  });

  it("无 192.168 时按 10.x -> 172.16-31.x -> 首项 -> 127.0.0.1 回退", () => {
    expect(pickDefaultLanIp(["172.20.0.1", "10.0.0.5"])).toBe("10.0.0.5");
    expect(pickDefaultLanIp(["169.254.1.2", "172.18.0.9"])).toBe("172.18.0.9");
    expect(pickDefaultLanIp(["169.254.1.2"])).toBe("169.254.1.2");
    expect(pickDefaultLanIp([])).toBe("127.0.0.1");
    expect(pickDefaultLanIp(undefined)).toBe("127.0.0.1");
  });
});

describe("detectChannelMapPreset", () => {
  it("准确识别立体声/左转双/右转双/交换与自定义映射", () => {
    expect(detectChannelMapPreset([])).toBe("stereo");
    expect(detectChannelMapPreset([[0, 0], [1, 1]])).toBe("stereo");
    expect(detectChannelMapPreset(CHANNEL_MAP_PRESET_PAIRS.left_mono)).toBe("left_mono");
    expect(detectChannelMapPreset(CHANNEL_MAP_PRESET_PAIRS.right_mono)).toBe("right_mono");
    expect(detectChannelMapPreset(CHANNEL_MAP_PRESET_PAIRS.swap)).toBe("swap");
    expect(detectChannelMapPreset([[0, 0]])).toBe("custom");
  });
});
