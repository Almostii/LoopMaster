import { useState } from "react";
import { useI18n } from "../i18n";

/**
 * 手动添加 VBAN 网络节点对话框（mDNS 不可用时的回退路径）。
 * 用户输入目标电脑的显示名、IP、端口、流名等，确认后回调 `onSubmit`。
 */
export default function AddManualVbanNodeDialog({
  open,
  onClose,
  onSubmit,
}: {
  open: boolean;
  onClose: () => void;
  onSubmit: (params: {
    name: string;
    address: string;
    port: number;
    stream_name: string;
    sample_rate?: number;
    channels?: number;
  }) => void;
}) {
  const { t } = useI18n();
  const [name, setName] = useState("");
  const [address, setAddress] = useState("");
  const [port, setPort] = useState("6980");
  const [streamName, setStreamName] = useState("");
  const [sampleRate, setSampleRate] = useState("48000");
  const [channels, setChannels] = useState("2");

  if (!open) return null;

  function handleSubmit() {
    const nameTrim = name.trim() || address.trim() || t("vban.defaultName");
    const portNum = parseInt(port, 10);
    const rateNum = parseInt(sampleRate, 10);
    const chNum = parseInt(channels, 10);
    onSubmit({
      name: nameTrim,
      address: address.trim(),
      port: Number.isFinite(portNum) && portNum > 0 ? portNum : 6980,
      stream_name: streamName.trim(),
      sample_rate: Number.isFinite(rateNum) && rateNum > 0 ? rateNum : 48000,
      channels: Number.isFinite(chNum) && chNum > 0 ? chNum : 2,
    });
    // 提交后清空表单（下次打开重新填写）。
    setName("");
    setAddress("");
    setPort("6980");
    setStreamName("");
    setSampleRate("48000");
    setChannels("2");
    onClose();
  }

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div className="modal-dialog" onClick={(e) => e.stopPropagation()}>
        <div className="modal-title">{t("vban.title")}</div>
        <div className="modal-desc">{t("vban.desc")}</div>

        <div className="modal-form">
          <label className="modal-field">
            <span className="modal-label">{t("vban.nameLabel")}</span>
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder={t("vban.namePlaceholder")}
              autoFocus
            />
          </label>
          <label className="modal-field">
            <span className="modal-label">{t("vban.ipLabel")}</span>
            <input
              value={address}
              onChange={(e) => setAddress(e.target.value)}
              placeholder={t("vban.ipPlaceholder")}
            />
          </label>
          <div className="modal-row">
            <label className="modal-field">
              <span className="modal-label">{t("vban.portLabel")}</span>
              <input
                value={port}
                onChange={(e) => setPort(e.target.value)}
                placeholder="6980"
              />
            </label>
            <label className="modal-field">
              <span className="modal-label">{t("vban.sampleRateLabel")}</span>
              <input
                value={sampleRate}
                onChange={(e) => setSampleRate(e.target.value)}
                placeholder="48000"
              />
            </label>
            <label className="modal-field">
              <span className="modal-label">{t("vban.channelsLabel")}</span>
              <input
                value={channels}
                onChange={(e) => setChannels(e.target.value)}
                placeholder="2"
              />
            </label>
          </div>
          <label className="modal-field">
            <span className="modal-label">{t("vban.streamLabel")}</span>
            <input
              value={streamName}
              onChange={(e) => setStreamName(e.target.value)}
              placeholder={t("vban.streamPlaceholder")}
            />
          </label>
        </div>

        <div className="modal-actions">
          <button type="button" className="btn-secondary" onClick={onClose}>
            {t("common.cancel")}
          </button>
          <button
            type="button"
            className="btn-primary"
            disabled={!address.trim()}
            onClick={handleSubmit}
          >
            {t("common.add")}
          </button>
        </div>
      </div>
    </div>
  );
}
