import { useRef, useState } from "react";
import { Check, ChevronDown, Cloud, Cpu, Download, ExternalLink, RefreshCw, Square } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { api, type AsrModelEntry, type AsrVariant } from "../../lib/api";
import { formatBytes } from "../../lib/format";
import { CLOUD_ASR_PRESETS } from "../../lib/providers";
import { resolveLocalModelId, useStore } from "../../store";
import { KeyStatusRow } from "./KeyStatusRow";

const VARIANT_LABEL: Record<AsrVariant, string> = {
  vulkan: "Vulkan GPU",
  cuda13: "CUDA 13 GPU",
  cpu: "CPU (AVX2)",
  "cpu-legacy": "CPU Legacy",
};

function formatSizeMb(mb: number): string {
  return mb >= 1024 ? `${(mb / 1024).toFixed(2)} GB` : `${mb} MB`;
}

function cleanGpuName(name?: string | null): string {
  if (!name) return "";
  return name.replace(/\s*\((NVIDIA|AMD|Intel)\)\s*$/i, "").trim();
}

export function AsrSettingsSection() {
  const { asrStatus, asrKeyStatus, prefs, refreshAsrStatus, saveAsrKey, savePrefs } = useStore(
    useShallow((s) => ({
      asrStatus: s.asrStatus,
      asrKeyStatus: s.asrKeyStatus,
      prefs: s.prefs,
      refreshAsrStatus: s.refreshAsrStatus,
      saveAsrKey: s.saveAsrKey,
      savePrefs: s.savePrefs,
    })),
  );

  const [mode, setMode] = useState<"local" | "cloud">(() => (prefs.asrChoice.startsWith("cloud:") ? "cloud" : "local"));
  const [othersOpen, setOthersOpen] = useState(false);
  const [hwOpen, setHwOpen] = useState(false);

  const [dlTarget, setDlTarget] = useState<string | null>(null);
  const [dlInfo, setDlInfo] = useState<{ stage: string; pct?: number; received?: number; total?: number } | null>(null);
  const [dlMsg, setDlMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [probing, setProbing] = useState(false);
  const dlAbortRef = useRef<AbortController | null>(null);

  const [asrId, setAsrId] = useState("doubao");
  const [asrKeyInput, setAsrKeyInput] = useState("");
  const [asrMsg, setAsrMsg] = useState<string | null>(null);

  const hw = asrStatus?.hardware;
  const appleSilicon = hw?.os === "macos" && hw?.arch === "aarch64";
  const variantLabel = (v: AsrVariant) => (appleSilicon && v === "cpu" ? "Apple Silicon (Metal)" : VARIANT_LABEL[v]);
  const rt = asrStatus?.runtime;
  const models = asrStatus?.models ?? [];
  const activeLocalId = resolveLocalModelId(prefs.asrChoice, asrStatus);
  const activeAsr = CLOUD_ASR_PRESETS.find((p) => p.id === asrId) ?? CLOUD_ASR_PRESETS[0];

  const startDownload = async (opts: { modelId?: string; variant?: string; runtimeOnly?: boolean; label: string }) => {
    if (dlTarget || probing) return;
    const ctrl = new AbortController();
    dlAbortRef.current = ctrl;
    setDlTarget(opts.runtimeOnly ? `runtime:${opts.variant ?? "auto"}` : opts.modelId ?? "default");
    setDlMsg(null);
    setDlInfo({ stage: `准备下载 ${opts.label}...` });
    try {
      await api.downloadAsrModel({
        requestId: crypto.randomUUID(),
        modelId: opts.modelId,
        variant: opts.variant,
        runtimeOnly: opts.runtimeOnly,
        signal: ctrl.signal,
        onProgress: (p) => setDlInfo({ stage: p.stage, pct: p.pct, received: p.received, total: p.total }),
      });
      await refreshAsrStatus();
      if (opts.modelId) {
        savePrefs({ asrChoice: `local:${opts.modelId}` });
      }
      setDlMsg({ ok: true, text: `${opts.label} 已安装并校验就绪` });
    } catch (err) {
      if (!(err instanceof DOMException && err.name === "AbortError")) {
        setDlMsg({ ok: false, text: err instanceof Error ? err.message : "下载或校验失败" });
      }
    } finally {
      dlAbortRef.current = null;
      setDlTarget(null);
      setDlInfo(null);
    }
  };

  const switchVariant = async (variant: string, forceHardware = false) => {
    if (dlTarget || probing) return;
    setProbing(true);
    setDlMsg(null);
    try {
      const res = await api.probeAsrRuntime({ variant, forceHardware });
      if (res.needsDownload && res.variant) {
        setProbing(false);
        await startDownload({
          variant: res.variant,
          runtimeOnly: true,
          label: `CrispASR ${variantLabel(res.variant)}（约 ${res.approxMb ?? 20} MB）`,
        });
        return;
      }
      await refreshAsrStatus();
      setDlMsg({ ok: true, text: "硬件探测与试跑校验完成" });
    } catch (err) {
      setDlMsg({ ok: false, text: err instanceof Error ? err.message : "硬件试跑校验失败" });
    } finally {
      setProbing(false);
    }
  };

  const primaryModel =
    models.find((m) => m.id === activeLocalId) ?? models.find((m) => m.recommended) ?? models[0] ?? null;
  const otherModels = models.filter((m) => m.id !== primaryModel?.id);

  const cpuFallbackVar: AsrVariant = appleSilicon ? "cpu" : hw?.avx2 === false ? "cpu-legacy" : "cpu";
  const variantOptions: { key: string; label: string }[] = [{ key: "auto", label: "自动推荐" }];
  if (hw?.hasDiscreteGpu) variantOptions.push({ key: "vulkan", label: "Vulkan GPU" });
  if (hw?.hasNvidia) variantOptions.push({ key: "cuda13", label: "CUDA 13" });
  variantOptions.push({
    key: cpuFallbackVar,
    label: appleSilicon ? "Apple Silicon" : hw?.avx2 === false ? "CPU Legacy" : "纯 CPU",
  });

  const currentVariantKey = rt?.activeVariant ?? rt?.preferredVariant ?? hw?.recommendedVariant ?? "auto";
  const configuredCloudCount = CLOUD_ASR_PRESETS.filter((p) => p.needsKey && asrKeyStatus[p.id]).length;
  const gpuText = cleanGpuName(rt?.gpuName);
  const hwSummaryRight = rt?.activeVariant
    ? `${variantLabel(rt.activeVariant)}${rt.verified ? " · 已就绪" : ""}`
    : hw?.windowsArm64
      ? "ARM64 需走云端"
      : "待探测";

  const renderModelRow = (m: AsrModelEntry) => {
    const isSelected =
      prefs.asrChoice === `local:${m.id}` || (!prefs.asrChoice.startsWith("cloud:") && activeLocalId === m.id);
    const isBusyThis = dlTarget === m.id;
    return (
      <div key={m.id} className={`asr-model-row ${isSelected ? "on" : ""}`}>
        <div className="asr-model-left">
          <span className={`asr-radio ${isSelected ? "on" : ""}`} aria-hidden />
          <div className="asr-model-meta">
            <div className="row-tight">
              <span className="asr-model-title">{m.name}</span>
              <span className="asr-size-tag">{formatSizeMb(m.sizeMb)}</span>
              {m.recommended && <span className="asr-rec-tag">推荐</span>}
            </div>
            <p className="s-row-desc">{m.note}</p>
          </div>
        </div>

        {isBusyThis ? (
          <button type="button" className="btn sm danger" onClick={() => dlAbortRef.current?.abort()}>
            <Square size={12} /> 取消
          </button>
        ) : m.installed ? (
          <div className="row-tight">
            {!asrStatus?.engineReady && (
              <button
                type="button"
                className="btn sm"
                disabled={!!dlTarget || probing || hw?.windowsArm64}
                onClick={() => void startDownload({ modelId: m.id, label: m.name })}
              >
                <Download size={13} /> 补装引擎
              </button>
            )}
            {isSelected ? (
              <span className="asr-active-tag">
                <Check size={13} /> 当前默认
              </span>
            ) : (
              <button
                type="button"
                className="btn sm"
                onClick={() => savePrefs({ asrChoice: `local:${m.id}` })}
              >
                设为默认
              </button>
            )}
          </div>
        ) : (
          <button
            type="button"
            className="btn sm"
            disabled={!!dlTarget || probing || hw?.windowsArm64}
            onClick={() => void startDownload({ modelId: m.id, label: m.name })}
          >
            <Download size={13} /> 下载
          </button>
        )}
      </div>
    );
  };

  return (
    <div className="settings-pane">
      <section className="s-group">
        <div className="s-group-head">
          <span className="s-group-title">语音识别方式</span>
        </div>
        <div className="asr-mode-grid" role="tablist" aria-label="语音识别方式">
          <button
            type="button"
            role="tab"
            aria-selected={mode === "local"}
            className={`asr-mode-card ${mode === "local" ? "on" : ""}`}
            onClick={() => setMode("local")}
          >
            <div className="asr-mode-head">
              <span className="asr-mode-ico">
                <Cpu size={15} />
              </span>
              <span>本机模型</span>
            </div>
            <p className="asr-mode-desc">免费，音频不出本机</p>
          </button>

          <button
            type="button"
            role="tab"
            aria-selected={mode === "cloud"}
            className={`asr-mode-card ${mode === "cloud" ? "on" : ""}`}
            onClick={() => setMode("cloud")}
          >
            <div className="asr-mode-head">
              <span className="asr-mode-ico">
                <Cloud size={15} />
              </span>
              <span>云端服务</span>
              {configuredCloudCount > 0 && <span className="asr-size-tag">已配 {configuredCloudCount}</span>}
            </div>
            <p className="asr-mode-desc">更快，需填 API Key，按需备选</p>
          </button>
        </div>
      </section>

      {mode === "local" ? (
        <>
          <section className="s-group">
            <div className="s-group-head">
              <span className="s-group-title">当前模型</span>
              <button
                type="button"
                className="btn sm ghost"
                onClick={() => void refreshAsrStatus()}
                disabled={!!dlTarget}
              >
                <RefreshCw size={13} /> 刷新状态
              </button>
            </div>

            <div className="s-card">
              {primaryModel ? (
                renderModelRow(primaryModel)
              ) : (
                <div className="s-row">
                  <span className="s-row-desc">正在探测本机硬件与离线模型状态...</span>
                </div>
              )}

              {dlInfo && (
                <div className="asr-dl-box">
                  <div className="row-between small muted">
                    <span>{dlInfo.stage}</span>
                    {dlInfo.total ? (
                      <span>
                        {formatBytes(dlInfo.received)} / {formatBytes(dlInfo.total)} (
                        {Math.round(((dlInfo.received ?? 0) / dlInfo.total) * 100)}%)
                      </span>
                    ) : typeof dlInfo.pct === "number" ? (
                      <span>{Math.round(dlInfo.pct * 100)}%</span>
                    ) : null}
                  </div>
                  <div className="bar">
                    <div
                      style={{
                        width: `${
                          dlInfo.total
                            ? Math.max(3, ((dlInfo.received ?? 0) / dlInfo.total) * 100)
                            : typeof dlInfo.pct === "number"
                              ? Math.max(3, dlInfo.pct * 100)
                              : 20
                        }%`,
                      }}
                    />
                  </div>
                </div>
              )}
            </div>

            {dlMsg && <p className={dlMsg.ok ? "ok-text small" : "error-text small"}>{dlMsg.text}</p>}
          </section>

          <section className="s-group">
            <div className="s-card">
              {otherModels.length > 0 && (
                <div className="s-card-disclosure">
                  <button
                    type="button"
                    className="s-disclosure-head"
                    aria-expanded={othersOpen}
                    onClick={() => setOthersOpen((v) => !v)}
                  >
                    <div className="s-row-meta">
                      <span className="s-row-label">其他本地模型</span>
                      <span className="s-row-desc">按硬件轻重可选 SenseVoice 或 Qwen3-ASR 1.7B</span>
                    </div>
                    <div className="s-disclosure-right">
                      <span>{otherModels.length} 个可选</span>
                      <ChevronDown size={14} className={othersOpen ? "flip" : ""} />
                    </div>
                  </button>
                  {othersOpen && (
                    <div className="asr-sublist">
                      {otherModels.map((m) => renderModelRow(m))}
                      <p className="asr-license-note">
                        SenseVoice-Small 遵循 FunASR Model License v1.1（按需在线下载）。
                      </p>
                    </div>
                  )}
                </div>
              )}

              <div className="s-card-disclosure">
                <button
                  type="button"
                  className="s-disclosure-head"
                  aria-expanded={hwOpen}
                  onClick={() => setHwOpen((v) => !v)}
                >
                  <div className="s-row-meta">
                    <span className="s-row-label">硬件与加速引擎</span>
                    <span className="s-row-desc">CrispASR {rt?.version ?? "v0.8.55"} · 自动适配 GPU / CPU</span>
                  </div>
                  <div className="s-disclosure-right">
                    <span>{hwSummaryRight}</span>
                    <ChevronDown size={14} className={hwOpen ? "flip" : ""} />
                  </div>
                </button>
                {hwOpen && (
                  <div className="s-disclosure-body">
                    <div className="s-row-inline">
                      <div className="s-row-meta">
                        <span className="s-row-label">
                          {rt?.activeVariant ? variantLabel(rt.activeVariant) : "推理引擎未安装"}
                          {gpuText ? ` · ${gpuText}` : ""}
                        </span>
                        <span className="s-row-desc">
                          {hw?.summary ?? "正在探测硬件..."}
                          {asrStatus?.vadReady ? " · Silero VAD 已就绪" : ""}
                        </span>
                        {rt?.fallbackReason && <span className="error-text small">{rt.fallbackReason}</span>}
                      </div>
                      <button
                        type="button"
                        className="btn sm"
                        onClick={() => void switchVariant(currentVariantKey, true)}
                        disabled={!!dlTarget || probing}
                      >
                        <RefreshCw size={13} className={probing ? "spin" : ""} /> {probing ? "探测中…" : "重新探测"}
                      </button>
                    </div>

                    {hw?.windowsArm64 ? (
                      <p className="s-row-desc">Windows ARM64 首版不提供离线二进制，请切换上方「云端服务」。</p>
                    ) : (
                      <div className="s-row-inline">
                        <span className="s-row-label">加速模式</span>
                        <div className="seg-control" role="radiogroup" aria-label="CrispASR 加速模式">
                          {variantOptions.map((opt) => (
                            <button
                              key={opt.key}
                              type="button"
                              role="radio"
                              aria-checked={currentVariantKey === opt.key}
                              className={currentVariantKey === opt.key ? "on" : ""}
                              disabled={!!dlTarget || probing}
                              onClick={() => void switchVariant(opt.key)}
                            >
                              {opt.label}
                            </button>
                          ))}
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </div>
            </div>
          </section>
        </>
      ) : (
        <section className="s-group">
          <div className="s-group-head">
            <span className="s-group-title">云端识别服务商</span>
          </div>
          <div className="s-card">
            <div className="s-row-col">
              <div className="s-tab-row" role="tablist" aria-label="云端语音识别服务商">
                {CLOUD_ASR_PRESETS.map((p) => {
                  const active = asrId === p.id;
                  const configured = p.needsKey && !!asrKeyStatus[p.id];
                  return (
                    <button
                      key={p.id}
                      type="button"
                      role="tab"
                      aria-selected={active}
                      className={`s-tab-pill ${active ? "on" : ""}`}
                      onClick={() => {
                        setAsrId(p.id);
                        setAsrKeyInput("");
                        setAsrMsg(null);
                      }}
                    >
                      {configured && <span className="s-tab-dot" aria-hidden />}
                      <span>{p.name}</span>
                    </button>
                  );
                })}
              </div>

              <div className="row-between">
                <span className="s-row-desc">{activeAsr.note}</span>
                {activeAsr.keyUrl && (
                  <a className="link-btn" href={activeAsr.keyUrl} target="_blank" rel="noreferrer">
                    申请 Key <ExternalLink size={11} />
                  </a>
                )}
              </div>

              {activeAsr.needsKey ? (
                <KeyStatusRow
                  has={!!asrKeyStatus[activeAsr.id]}
                  value={asrKeyInput}
                  onValue={setAsrKeyInput}
                  placeholder={`输入 ${activeAsr.name} API Key`}
                  onSave={async () => {
                    await saveAsrKey(activeAsr.id, asrKeyInput.trim());
                    setAsrKeyInput("");
                    setAsrMsg("云端识别 Key 已更新");
                  }}
                  onDelete={async () => {
                    await saveAsrKey(activeAsr.id, "");
                    setAsrMsg("已清除该 Key");
                  }}
                />
              ) : (
                <p className="s-row-desc">该服务免 Key，接口地址：{activeAsr.baseUrl}</p>
              )}
              {asrMsg && <p className="ok-text small">{asrMsg}</p>}
            </div>
          </div>
        </section>
      )}
    </div>
  );
}
