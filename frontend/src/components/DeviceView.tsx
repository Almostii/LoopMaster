import { useEffect, useRef, useState } from "react";
import { QRCodeSVG } from "qrcode.react";
import { formatRelativeTime, useI18n } from "../i18n";
import { pickDefaultLanIp } from "../lib";
import type { NetworkNodeBrief, NodeIdentityBrief } from "../types";
import {
  checkNetworkFirewall,
  enableNetworkFirewall,
  forgetDevice,
  getNetworkNodes,
  getNodeIdentity,
  getPairingRequired,
  getPairingStatus,
  listTrustedDevices,
  onNodeRemoved,
  onNodeResolved,
  resetTrust,
  setNetworkEnabled,
  setPairingRequired,
  startPairing,
  stopPairing,
  type FirewallCheckResult,
  type PairingInfo,
  type TrustedDevice,
} from "../api";

const emptyIdentity: NodeIdentityBrief = {
  node_id: "",
  device_name: "",
  network_enabled: false,
  web_port: 0,
};

/** VBAN 默认端口（与后端 VBAN_SERVICE_PORT 一致），仅用于状态展示。 */
const vbanPortLabel = "6980";

/** 把配对剩余秒数格式化为 `M:SS` 显示。 */
function formatCountdown(secs: number): string {
  const safe = Math.max(0, Math.floor(secs));
  const m = Math.floor(safe / 60);
  const s = safe % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

/** 电脑显示器图标（紧凑卡片顶部使用）。 */
function MonitorDeviceIcon() {
  return (
    <svg
      width="46"
      height="38"
      viewBox="0 0 46 38"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <rect x="3" y="3" width="40" height="26" rx="2.5" />
      <line x1="15" y1="33" x2="31" y2="33" />
      <line x1="23" y1="29" x2="23" y2="33" />
    </svg>
  );
}

/** 节点 ID 短串（前 8 位），用于紧凑展示。 */
function shortId(nodeId: string): string {
  return nodeId.length > 8 ? `${nodeId.slice(0, 8)}…` : nodeId || "—";
}

/** 节点主地址：`IP:port` 短格式。 */
function primaryAddress(node: NetworkNodeBrief, emptyLabel: string): string {
  return node.addresses[0] ? `${node.addresses[0]}:${node.port}` : emptyLabel;
}

/** 网络设备查看页：展示本机身份与局域网发现的 VBAN 节点。 */
export default function DeviceView() {
  const { locale, t } = useI18n();
  const [identity, setIdentity] = useState<NodeIdentityBrief>(emptyIdentity);
  const [nodes, setNodes] = useState<NetworkNodeBrief[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const unlistenRefs = useRef<Array<() => void>>([]);

  // 加载本机身份与当前节点快照
  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    void Promise.all([getNodeIdentity(), getNetworkNodes()])
      .then(([id, list]) => {
        if (cancelled) return;
        setIdentity(id);
        setNodes(list);
        setError(null);
        // 仅展示防火墙放行状态，**不自动提权**：规则缺失/有遗留规则时由用户
        // 点「重新放行」显式授权（避免每次打开页面触发 UAC 与提权进程闪现）。
        if (id.network_enabled) {
          void checkNetworkFirewall()
            .then((fw) => {
              if (!cancelled) setFirewall(fw);
            })
            .catch(() => {});
        }
      })
      .catch((e) => {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  // 订阅节点上线/下线事件，实时更新列表
  useEffect(() => {
    let active = true;

    void onNodeResolved((node) => {
      if (!active) return;
      setNodes((prev) => {
        const exists = prev.some((n) => n.node_id === node.node_id);
        if (exists) return prev.map((n) => (n.node_id === node.node_id ? node : n));
        return [...prev, node];
      });
    }).then((un) => {
      if (!active) {
        un();
        return;
      }
      unlistenRefs.current.push(un);
    });
    void onNodeRemoved((nodeId) => {
      if (!active) return;
      setNodes((prev) => prev.filter((n) => n.node_id !== nodeId));
    }).then((un) => {
      if (!active) {
        un();
        return;
      }
      unlistenRefs.current.push(un);
    });

    return () => {
      active = false;
      unlistenRefs.current.forEach((un) => un());
      unlistenRefs.current = [];
    };
  }, []);

  // 切换网络功能开关
  const [toggling, setToggling] = useState(false);
  // 防火墙放行状态（开启网络功能时展示两条规则各自状态）。
  const [firewall, setFirewall] = useState<FirewallCheckResult | null>(null);
  // 手动"重新放行"进行中标记与失败文案（UAC 被拒/规则校验失败时展示）。
  const [firewallToggling, setFirewallToggling] = useState(false);
  const [firewallError, setFirewallError] = useState<string | null>(null);
  // 配对开关与可信设备（默认开放访问；开启"要求配对"后展示二维码配对）。
  const [requirePairing, setRequirePairing] = useState(false);
  const [pairing, setPairing] = useState<PairingInfo | null>(null);
  const [pairingRemaining, setPairingRemaining] = useState(0);
  const [devices, setDevices] = useState<TrustedDevice[]>([]);
  const [pairingBusy, setPairingBusy] = useState(false);
  const [pairingError, setPairingError] = useState<string | null>(null);
  // 多网卡时允许用户点选切换访问/二维码使用的本机 IP，以及一键复制链接反馈。
  const [selectedIp, setSelectedIp] = useState<string>("");
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    const addrs = identity.addresses ?? [];
    if (addrs.length === 0) {
      setSelectedIp("");
      return;
    }
    setSelectedIp((prev) => (prev && addrs.includes(prev) ? prev : pickDefaultLanIp(addrs)));
  }, [identity.addresses]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
    };
  }, []);

  async function handleCopyUrl(url: string) {
    if (!url) return;
    try {
      await navigator.clipboard.writeText(url);
    } catch {
      const ta = document.createElement("textarea");
      ta.value = url;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      document.body.removeChild(ta);
    }
    setCopied(true);
    if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
    copyTimerRef.current = window.setTimeout(() => {
      setCopied(false);
      copyTimerRef.current = null;
    }, 2000);
  }

  // 配对倒计时：开启后每秒递减，到 0 自动停止定时器并关闭展示；
  // 窗口开启期间每 3 秒刷新一次已配对设备与窗口状态，使手机扫码配对后自动入列。
  useEffect(() => {
    if (!pairing || pairing.expires_in_secs <= 0) {
      setPairingRemaining(0);
      return;
    }
    let active = true;
    setPairingRemaining(pairing.expires_in_secs);
    let ticks = 0;
    const timer = window.setInterval(() => {
      ticks += 1;
      setPairingRemaining((prev) => {
        if (prev <= 1) {
          window.clearInterval(timer);
          return 0;
        }
        return prev - 1;
      });
      if (ticks % 3 === 0) {
        void Promise.all([listTrustedDevices(), getPairingStatus()])
          .then(([deviceList, status]) => {
            if (!active) return;
            setDevices(deviceList);
            if (!status) {
              setPairing(null);
            }
          })
          .catch(() => {});
      }
    }, 1000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [pairing]);

  // 刷新配对开关、可信设备与配对窗口状态。
  useEffect(() => {
    if (!identity.network_enabled) {
      setPairing(null);
      setDevices([]);
      return;
    }
    let cancelled = false;
    void Promise.all([getPairingRequired(), listTrustedDevices(), getPairingStatus()])
      .then(([required, deviceList, pairingStatus]) => {
        if (cancelled) return;
        setRequirePairing(required);
        setDevices(deviceList);
        setPairing(pairingStatus);
      })
      .catch((e: unknown) => {
        if (cancelled) return;
        setPairingError(e instanceof Error ? e.message : t("device.errReadPairing"));
      });
    return () => {
      cancelled = true;
    };
  }, [identity.network_enabled, identity.web_port]);

  async function handleTogglePairing(enabled: boolean) {
    if (pairingBusy) return;
    setPairingBusy(true);
    setPairingError(null);
    try {
      await setPairingRequired(enabled);
      setRequirePairing(enabled);
      if (!enabled) {
        // 关闭配对：同步结束后端配对窗口并收起可信设备管理。
        await stopPairing().catch(() => {});
        setPairing(null);
      }
    } catch (e) {
      setPairingError(e instanceof Error ? e.message : t("device.errTogglePairing"));
    } finally {
      setPairingBusy(false);
    }
  }

  async function handleAddDevice() {
    if (pairingBusy) return;
    setPairingBusy(true);
    setPairingError(null);
    try {
      setPairing(await startPairing());
    } catch (e) {
      setPairingError(e instanceof Error ? e.message : t("device.errStartPairing"));
    } finally {
      setPairingBusy(false);
    }
  }

  async function handleClosePairing() {
    setPairingBusy(true);
    try {
      await stopPairing();
    } catch {
      // 关闭失败不阻塞界面
    }
    setPairing(null);
    setPairingBusy(false);
  }

  async function handleForgetDevice(deviceId: string) {
    try {
      await forgetDevice(deviceId);
      setDevices((prev) => prev.filter((device) => device.id !== deviceId));
    } catch (e) {
      setPairingError(e instanceof Error ? e.message : t("device.errForgetDevice"));
    }
  }

  async function handleResetAll() {
    if (!window.confirm(t("device.resetAllConfirm"))) {
      return;
    }
    try {
      await resetTrust();
      setDevices([]);
    } catch (e) {
      setPairingError(e instanceof Error ? e.message : t("device.errResetTrust"));
    }
  }

  // 远程访问与二维码地址：支持多网卡手动切换，默认优先 192.168.x.x 物理局域网口。
  const lanHost =
    (selectedIp && identity.addresses?.includes(selectedIp) ? selectedIp : "") ||
    pickDefaultLanIp(identity.addresses);
  const effectiveWebPort = identity.web_port > 0 ? identity.web_port : 8920;
  const directConsoleUrl =
    identity.network_enabled && identity.web_port > 0
      ? `http://${lanHost}:${identity.web_port}`
      : "";
  const pairingUrl = pairing
    ? `http://${lanHost}:${effectiveWebPort}/pair#secret=${pairing.secret}`
    : "";

  // 确保防火墙放行 VBAN（UDP）与 Web 控制台（TCP）：规则缺失时自动提权放行，
  // 用户只需确认一次 UAC；已放行的规则不会重复提权。
  async function ensureFirewall(): Promise<FirewallCheckResult> {
    try {
      const current = await checkNetworkFirewall();
      if (current.rule_exists) {
        setFirewall(current); // 两条都已放行：展示状态，不展示错误
        setFirewallError(null);
        return current;
      }
      // 规则缺失：自动提权放行（弹一次 UAC）。
      const result = await enableNetworkFirewall();
      setFirewall(result);
      // 后端在规则校验失败时返回 Err，此处不会命中；仍保留兜底判断。
      setFirewallError(result.rule_exists ? null : result.message);
      return result;
    } catch (e) {
      // 自动放行被拒（用户拒绝 UAC）或规则校验失败：保留明确错误文案。
      const message =
        e instanceof Error
          ? e.message
          : t("device.fwFallbackMsg");
      setFirewall({
        port_available: true,
        rule_exists: false,
        vban_rule_exists: false,
        web_rule_exists: false,
        webrtc_rule_exists: false,
        checked: true,
        message,
      });
      setFirewallError(message);
      return {
        port_available: true,
        rule_exists: false,
        vban_rule_exists: false,
        web_rule_exists: false,
        webrtc_rule_exists: false,
        checked: true,
        message,
      };
    }
  }

  // 手动重试放行：重新走一次检测 + 提权，并把失败原因直接显示出来。
  async function handleRetryFirewall() {
    setFirewallToggling(true);
    setFirewallError(null);
    try {
      const current = await checkNetworkFirewall();
      if (current.rule_exists) {
        setFirewall(current);
        return;
      }
      setFirewall(await enableNetworkFirewall());
    } catch (e) {
      const message = e instanceof Error ? e.message : t("device.fwFailedMsg");
      setFirewallError(message);
      setFirewall((prev) =>
        prev
          ? { ...prev, message }
          : {
              port_available: true,
              rule_exists: false,
              vban_rule_exists: false,
              web_rule_exists: false,
              webrtc_rule_exists: false,
              checked: true,
              message,
            },
      );
    } finally {
      setFirewallToggling(false);
    }
  }

  async function handleToggleNetwork(enabled: boolean) {
    if (toggling) return;
    setToggling(true);
    try {
      const updated = await setNetworkEnabled(enabled);
      setIdentity(updated);
      // 关闭时立即清空节点列表，不等远端 mDNS 缓存（TTL）过期，
      // 保证"局域网电脑"区与网络功能状态一致。
      if (!updated.network_enabled) {
        setNodes([]);
        setFirewall(null);
        setFirewallError(null);
      } else {
        // 开启后自动放行防火墙（规则缺失时提权 UAC），无需手动。
        setFirewall(await ensureFirewall());
      }
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setToggling(false);
    }
  }

  // 网络功能开关变化时同步节点列表：关闭即清空（不展示已下线的本机/缓存节点）。
  useEffect(() => {
    if (!identity.network_enabled) {
      setNodes([]);
    }
  }, [identity.network_enabled]);

  // 排除本机自身：本机 Advertiser 的 mDNS 广播也会被本机 Browser 收到，
  // 会把本机误报为"其他电脑"。
  const displayNodes = nodes.filter((n) => n.node_id !== identity.node_id);

  return (
    <div className="device-view">
      {/* 本机身份卡 */}
      <section className="device-local-card">
        <div className="device-local-head">
          <span className="device-local-badge">{t("device.localBadge")}</span>
          <span className="device-local-name">{identity.device_name || "LoopMaster-PC"}</span>
          <span
            className={`device-local-status ${
              identity.network_enabled ? "online" : "offline"
            }`}
          >
            {identity.network_enabled ? t("device.networkOn") : t("device.networkOff")}
          </span>
          <div className="device-local-switch">
            <label className="switch" title={t("device.networkToggleTitle")}>
              <input
                type="checkbox"
                checked={identity.network_enabled}
                disabled={toggling}
                onChange={(e) => void handleToggleNetwork(e.target.checked)}
              />
              <span className="slider-round" />
            </label>
          </div>
        </div>
        <div className="device-local-meta">
          <div className="device-meta-item">
            <span className="device-meta-label">{t("device.nodeIdLabel")}</span>
            <span
              className="device-meta-value device-mono device-meta-truncate"
              title={identity.node_id || undefined}
            >
              {identity.node_id || t("device.nodeIdPending")}
            </span>
          </div>
          <div className="device-meta-item">
            <span className="device-meta-label">{t("device.accessUrlLabel")}</span>
            <span className="device-meta-value device-mono device-url-row">
              {directConsoleUrl ? (
                <>
                  <span>{directConsoleUrl}</span>
                  <button
                    type="button"
                    className="device-copy-btn"
                    onClick={() => void handleCopyUrl(directConsoleUrl)}
                  >
                    {copied ? t("common.copied") : t("common.copy")}
                  </button>
                </>
              ) : (
                t("device.notEnabled")
              )}
            </span>
          </div>
          {/* 本机 IP：多网卡时支持点选切换访问地址与二维码使用的网段 */}
          <div className="device-meta-item">
            <span className="device-meta-label">{t("device.localIpLabel")}</span>
            <div className="device-meta-value device-mono device-meta-wrap">
              {identity.addresses && identity.addresses.length > 1 ? (
                <div className="device-ip-chips" title={t("device.ipChipTitle")}>
                  {identity.addresses.map((addr) => (
                    <button
                      key={addr}
                      type="button"
                      className={`device-ip-chip ${addr === lanHost ? "active" : ""}`}
                      onClick={() => setSelectedIp(addr)}
                    >
                      {addr}
                    </button>
                  ))}
                </div>
              ) : identity.addresses && identity.addresses.length === 1 ? (
                identity.addresses[0]
              ) : (
                t("device.noLanAddr")
              )}
            </div>
          </div>
          {identity.network_enabled && (
            <div className="device-pair-toggle">
              <div className="device-pair-row">
                <div className="device-pair-copy">
                  <span className="device-pair-toggle-label">{t("device.requirePairing")}</span>
                  <span className="device-pair-toggle-hint">
                    {requirePairing
                      ? t("device.requirePairingOnHint")
                      : t("device.requirePairingOffHint")}
                  </span>
                </div>
                <label className="switch" title={t("device.requirePairing")}>
                  <input
                    type="checkbox"
                    checked={requirePairing}
                    disabled={pairingBusy}
                    onChange={(e) => void handleTogglePairing(e.target.checked)}
                  />
                  <span className="slider-round" />
                </label>
              </div>
            </div>
          )}
          {/* 防火墙放行状态：正常时一行小徽章，异常时才展示"重新放行"与说明 */}
          {identity.network_enabled && firewall && (
            <div className="device-firewall-status">
              <span
                className={`device-firewall-badge ${
                  firewall.vban_rule_exists ? "ok" : "warn"
                }`}
              >
                VBAN UDP {vbanPortLabel}{" "}
                {firewall.vban_rule_exists ? t("device.fwAllowed") : t("device.fwBlocked")}
              </span>
              <span
                className={`device-firewall-badge ${
                  firewall.web_rule_exists ? "ok" : "warn"
                }`}
              >
                Web TCP {identity.web_port > 0 ? identity.web_port : "—"}{" "}
                {firewall.web_rule_exists ? t("device.fwAllowed") : t("device.fwBlocked")}
              </span>
              <span
                className={`device-firewall-badge ${
                  firewall.webrtc_rule_exists ? "ok" : "warn"
                }`}
              >
                WebRTC UDP{" "}
                {firewall.webrtc_rule_exists ? t("device.fwAllowed") : t("device.fwBlocked")}
              </span>
              {!firewall.rule_exists && (
                <button
                  type="button"
                  className="device-firewall-retry"
                  onClick={() => void handleRetryFirewall()}
                  disabled={firewallToggling}
                >
                  {firewallToggling ? t("device.fwRetrying") : t("device.fwRetry")}
                </button>
              )}
            </div>
          )}
          {identity.network_enabled && firewall && !firewall.rule_exists && (
            <div className="device-firewall-desc">
              {firewallError ?? firewall.message}
            </div>
          )}
        </div>
      </section>

      {/* 免配对直连二维码（默认开放访问模式下直接展示，手机扫码即用） */}
      {identity.network_enabled && !requirePairing && directConsoleUrl && (
        <section className="device-trust-card">
          <div className="device-trust-head">
            <div className="device-trust-titles">
              <div className="device-trust-title">{t("device.directQrTitle")}</div>
              <div className="device-trust-subtitle">{t("device.directQrSubtitle")}</div>
            </div>
          </div>
          <div className="pairing-box direct-qr-box">
            <div className="pairing-qr">
              <QRCodeSVG value={directConsoleUrl} size={156} bgColor="#ffffff" fgColor="#000000" />
            </div>
            <div className="pairing-meta">
              <div className="direct-qr-url-row">
                <span className="pairing-url">{directConsoleUrl}</span>
                <button
                  type="button"
                  className="device-copy-btn"
                  onClick={() => void handleCopyUrl(directConsoleUrl)}
                >
                  {copied ? t("common.copied") : t("device.copyAddress")}
                </button>
              </div>
              <div className="device-trust-desc">{t("device.directQrDesc")}</div>
              {identity.addresses && identity.addresses.length > 1 && (
                <div className="device-trust-desc">
                  {t("device.multiIpHintPrefix")}
                  <code className="device-inline-code">192.168.x.x</code>
                  {t("device.multiIpHintSuffix")}
                </div>
              )}
            </div>
          </div>
        </section>
      )}

      {/* 信任的设备与配对（仅"要求配对"模式下展示） */}
      {identity.network_enabled && requirePairing && (
        <section className="device-trust-card">
          <div className="device-trust-head">
            <div className="device-trust-titles">
              <div className="device-trust-title">{t("device.trustTitle")}</div>
              <div className="device-trust-subtitle">{t("device.trustSubtitle")}</div>
            </div>
            <button
              type="button"
              className="device-trust-add"
              onClick={() => void handleAddDevice()}
              disabled={pairingBusy}
            >
              {pairing && pairingRemaining > 0 ? t("device.regenerate") : t("device.addDevice")}
            </button>
          </div>
          {pairingError && <div className="device-trust-desc">{pairingError}</div>}
          {pairing && pairingRemaining > 0 && (
            <div className="pairing-box">
              <div className="pairing-qr">
                <QRCodeSVG value={pairingUrl} size={176} bgColor="#ffffff" fgColor="#000000" />
              </div>
              <div className="pairing-meta">
                <div className="pairing-pin-row">
                  <span className="pairing-pin-label">{t("device.backupPin")}</span>
                  <b className="pairing-pin-value">{pairing.pin}</b>
                  <span
                    className={`pairing-countdown ${
                      pairingRemaining <= 30 ? "warn" : ""
                    }`}
                  >
                    {t("device.expiresIn", { time: formatCountdown(pairingRemaining) })}
                  </span>
                </div>
                <div className="pairing-url">{pairingUrl}</div>
                <div className="device-trust-desc">{t("device.pairingDesc")}</div>
                <button
                  type="button"
                  className="device-trust-action"
                  onClick={() => void handleClosePairing()}
                >
                  {t("device.closePairing")}
                </button>
              </div>
            </div>
          )}
          <div className="device-trust-list">
            <div className="device-trust-list-head">
              <span>{t("device.pairedList")}</span>
              <span className="device-trust-list-count">{devices.length}</span>
            </div>
            {devices.length === 0 ? (
              <div className="device-trust-empty">{t("device.pairedEmpty")}</div>
            ) : (
              devices.map((device) => (
                <div key={device.id} className="device-row">
                  <div className="device-row-info">
                    <div className="device-row-name">{device.name}</div>
                    <div className="device-row-meta">
                      <span className="device-row-perm">{device.permission}</span>
                      <span className="device-row-dot">·</span>
                      <span className="device-row-time">
                        {formatRelativeTime(locale, device.last_seen_unix, "device")}
                      </span>
                    </div>
                  </div>
                  <button
                    type="button"
                    className="device-row-forget"
                    onClick={() => void handleForgetDevice(device.id)}
                    title={t("device.forgetTitle")}
                  >
                    {t("device.forget")}
                  </button>
                </div>
              ))
            )}
          </div>
          {devices.length > 0 && (
            <div className="device-trust-footer">
              <button
                type="button"
                className="device-trust-reset"
                onClick={() => void handleResetAll()}
              >
                {t("device.resetAllTrust")}
              </button>
            </div>
          )}
        </section>
      )}

      {/* 局域网节点列表（排除本机自身） */}
      <section className="device-nodes-section">
        <div className="device-nodes-head">
          <h3 className="device-nodes-title">{t("device.lanNodesTitle")}</h3>
          <span className="device-nodes-count">
            {t("device.lanNodesCount", { count: displayNodes.length })}
          </span>
        </div>

        {!identity.network_enabled ? (
          <div className="device-empty">
            {t("device.lanOfflineLine1")}
            <br />
            {t("device.lanOfflineLine2")}
          </div>
        ) : loading ? (
          <div className="device-empty">{t("device.scanning")}</div>
        ) : error ? (
          <div className="device-error">{error}</div>
        ) : displayNodes.length === 0 ? (
          <div className="device-empty">
            {t("device.lanEmptyLine1")}
            <br />
            {t("device.lanEmptyLine2")}
          </div>
        ) : (
          <ul className="device-node-list">
            {displayNodes.map((node) => (
              <li
                key={node.node_id}
                className="device-node-card"
                title={t("device.nodeTooltip", {
                  id: node.node_id,
                  addrs: node.addresses.join(", ") || "—",
                  rate: node.sample_rate,
                  ch: node.channels,
                  caps: node.caps || "—",
                })}
              >
                <div className="device-node-icon">
                  <MonitorDeviceIcon />
                </div>
                <div className="device-node-card-name">
                  {node.name || shortId(node.node_id)}
                </div>
                <div className="device-node-card-id device-mono">{shortId(node.node_id)}</div>
                <div className="device-node-card-addr device-mono">
                  {primaryAddress(node, t("device.noAddress"))}
                </div>
                <div className="device-node-card-foot">
                  <span className="device-node-dot" aria-hidden />
                  <span className="device-node-card-audio">
                    {node.sample_rate / 1000} kHz · {node.channels}ch
                  </span>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
