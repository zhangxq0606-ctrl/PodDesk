import { useEffect, useMemo, useState } from "react";
import { Check, ChevronDown, Copy, ExternalLink, Loader2, RefreshCw, Search, TerminalSquare, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { api, type AgentModel, type FoundAgent, type ProviderConfig } from "../../lib/api";
import { AGENT_META, CORE_PRESETS } from "../../lib/providers";
import { useStore } from "../../store";
import { KeyStatusRow } from "./KeyStatusRow";

const CLI_STATUS: Record<FoundAgent["login"], { text: string; tone: "ok" | "warn" | "idle" }> = {
  ready: { text: "可用", tone: "ok" },
  needsLogin: { text: "需登录", tone: "warn" },
  unknown: { text: "待验证", tone: "idle" },
};

const RECOMMENDED_API = new Set(["deepseek", "siliconflow", "openrouter", "ollama"]);
const agentModelsCache = new Map<string, AgentModel[]>();

function formatModelLabel(id: string, name?: string): { primary: string; secondary: string | null } {
  const cleanId = id.trim();
  const cleanName = name?.trim();
  if (!cleanName || cleanName.toLowerCase() === cleanId.toLowerCase()) {
    return { primary: cleanName || cleanId, secondary: null };
  }
  return { primary: cleanName, secondary: cleanId };
}

function AgentDetailPanel({
  agent,
  provider,
  isDefault,
  onSetDefault,
}: {
  agent: FoundAgent;
  provider: ProviderConfig;
  isDefault: boolean;
  onSetDefault: () => void;
}) {
  const { setAgentLoginState, saveProviderOverride } = useStore(
    useShallow((s) => ({
      setAgentLoginState: s.setAgentLoginState,
      saveProviderOverride: s.saveProviderOverride,
    })),
  );

  const meta = AGENT_META[agent.kind];
  const st = CLI_STATUS[agent.login];

  const [busy, setBusy] = useState<"probe" | "test" | "models" | null>(null);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const [copied, setCopied] = useState(false);
  const [fetched, setFetched] = useState<AgentModel[] | null>(() => agentModelsCache.get(agent.kind) ?? null);
  const [modelNames, setModelNames] = useState<Record<string, string>>(() =>
    Object.fromEntries((agentModelsCache.get(agent.kind) ?? []).map((m) => [m.id, m.name])),
  );
  const [modelsErr, setModelsErr] = useState<string | null>(null);
  const [modelFilter, setModelFilter] = useState("");
  const [extraModel, setExtraModel] = useState("");

  useEffect(() => {
    const cached = agentModelsCache.get(agent.kind) ?? null;
    setResult(null);
    setFetched(cached);
    setModelNames(Object.fromEntries((cached ?? []).map((m) => [m.id, m.name])));
    setModelsErr(null);
    setModelFilter("");
    setExtraModel("");
    setCopied(false);
  }, [agent.kind]);

  const picked = provider.models ?? [];
  const candidateIds = useMemo(() => {
    const raw = Array.from(
      new Set([
        ...(fetched?.map((m) => m.id) ?? []),
        ...meta.defaultModels,
        ...picked,
        ...(provider.model ? [provider.model] : []),
      ]),
    ).filter(Boolean);
    const pickedSet = new Set(picked);
    return [...raw.filter((id) => pickedSet.has(id)), ...raw.filter((id) => !pickedSet.has(id))];
  }, [fetched, meta.defaultModels, picked, provider.model]);

  const shownIds = useMemo(() => {
    const q = modelFilter.trim().toLowerCase();
    if (!q) return candidateIds;
    return candidateIds.filter((id) => `${id} ${modelNames[id] ?? ""}`.toLowerCase().includes(q));
  }, [candidateIds, modelFilter, modelNames]);

  const handleProbe = async () => {
    if (busy) return;
    setBusy("probe");
    setResult(null);
    try {
      const res = await api.probeAgent(agent.kind);
      await setAgentLoginState(agent.kind, res.login);
      if (res.login === "ready") {
        setResult({ ok: true, text: "已检测到有效登录，可直接使用 ✓" });
      } else if (res.login === "needsLogin") {
        setResult({ ok: false, text: `尚未登录，请在终端运行「${meta.loginCmd}」完成登录` });
      } else {
        setResult({ ok: false, text: "无法确认登录态，可尝试点击「试一下」直接验证" });
      }
    } catch (err) {
      setResult({ ok: false, text: err instanceof Error ? err.message : "检测失败" });
    } finally {
      setBusy(null);
    }
  };

  const handleTest = async () => {
    if (busy) return;
    setBusy("test");
    setResult(null);
    const t0 = performance.now();
    try {
      const reply = await api.streamChat({
        requestId: crypto.randomUUID(),
        provider: {
          id: agent.kind,
          protocol: "cli",
          baseUrl: "",
          model: provider.model || "",
        },
        system: "Reply with one short word.",
        messages: [{ role: "user", content: "ping" }],
        maxTokens: 1200,
      });
      await setAgentLoginState(agent.kind, "ready");
      const sec = ((performance.now() - t0) / 1000).toFixed(1);
      setResult({ ok: true, text: `可用 ✓ ${reply.trim().slice(0, 18) || "ok"}（${sec} 秒）` });
    } catch (err) {
      setResult({ ok: false, text: err instanceof Error ? err.message : "连接失败" });
    } finally {
      setBusy(null);
    }
  };

  const handleFetchModels = async () => {
    if (busy) return;
    setBusy("models");
    setModelsErr(null);
    try {
      const res = await api.getAgentModels(agent.kind);
      agentModelsCache.set(agent.kind, res.models);
      setFetched(res.models);
      setModelNames((prev) => ({
        ...prev,
        ...Object.fromEntries(res.models.map((m) => [m.id, m.name])),
      }));
      if (res.models.length === 0) {
        setModelsErr(`${meta.name} 未返回子模型列表，可在下方手动添加。`);
      }
    } catch (err) {
      setModelsErr(err instanceof Error ? err.message : "读取模型列表失败");
    } finally {
      setBusy(null);
    }
  };

  const togglePick = (id: string) => {
    const next = picked.includes(id) ? picked.filter((x) => x !== id) : [...picked, id];
    void saveProviderOverride(agent.kind, { models: next });
  };

  const addExtra = () => {
    const m = extraModel.trim();
    if (!m) return;
    if (!picked.includes(m)) {
      void saveProviderOverride(agent.kind, { models: [...picked, m] });
    }
    setExtraModel("");
  };

  const copyLogin = async () => {
    try {
      await navigator.clipboard.writeText(meta.loginCmd);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch {
      /* ignore clipboard error */
    }
  };

  const vendorLabel = meta.vendor.toLowerCase() !== meta.name.toLowerCase() ? meta.vendor : "";
  const subParts = [vendorLabel, agent.version, "免 API Key"].filter(Boolean);

  return (
    <div className="ai-wb-detail">
      <div className="ms-head">
        <div>
          <p className="ms-title">
            <span>{meta.name}</span>
            <span className={`pill ${st.tone === "ok" ? "ok" : st.tone === "warn" ? "warn" : ""}`}>{st.text}</span>
          </p>
          <p className="ai-sub-meta">
            <span>{subParts.join(" · ")}</span>
            <a className="link-btn" href={meta.installUrl} target="_blank" rel="noreferrer">
              官网说明 <ExternalLink size={11} />
            </a>
          </p>
        </div>

        <div className="row-tight">
          <button type="button" className="btn sm" disabled={busy !== null} onClick={() => void handleTest()}>
            {busy === "test" ? <Loader2 size={13} className="spin" /> : null}
            <span>试一下</span>
          </button>
          {agent.login !== "ready" && (
            <button type="button" className="btn sm ghost" disabled={busy !== null} onClick={() => void handleProbe()}>
              {busy === "probe" ? <Loader2 size={13} className="spin" /> : null}
              <span>检测登录</span>
            </button>
          )}
          {isDefault ? (
            <span className="pill ok">
              <Check size={12} /> 当前默认
            </span>
          ) : (
            <button type="button" className="btn sm primary" onClick={onSetDefault}>
              设为默认
            </button>
          )}
        </div>
      </div>

      {result && <p className={result.ok ? "ok-text small" : "error-text small"}>{result.text}</p>}

      {agent.login === "needsLogin" && (
        <div className="ms-callout">
          <TerminalSquare size={15} />
          <div>
            <p className="small">尚未登录。打开终端执行下方命令并完成授权后，点「检测登录」或「试一下」即可：</p>
            <div className="ms-cmd">
              <code>{meta.loginCmd}</code>
              <button type="button" className="icon-btn sm" onClick={() => void copyLogin()} title="复制命令">
                {copied ? <Check size={13} /> : <Copy size={13} />}
              </button>
            </div>
          </div>
        </div>
      )}

      <label>
        <span>默认子模型</span>
        <select
          value={provider.model || ""}
          onChange={(e) => void saveProviderOverride(agent.kind, { model: e.target.value })}
        >
          <option value="">跟随 {meta.name} 自身默认设置（推荐）</option>
          {candidateIds.map((m) => (
            <option key={m} value={m}>
              {formatModelLabel(m, modelNames[m]).primary}
            </option>
          ))}
        </select>
      </label>

      <div className="agent-models">
        <div className="agent-models-h">
          <span className="row-tight">
            <span>问答快捷切换子模型</span>
            {picked.length > 0 && <span className="pill">已选 {picked.length}</span>}
          </span>
          <div className="row-tight">
            {picked.length > 0 && (
              <button
                type="button"
                className="btn sm ghost"
                onClick={() => void saveProviderOverride(agent.kind, { models: [] })}
              >
                清空
              </button>
            )}
            <button type="button" className="btn sm" disabled={busy !== null} onClick={() => void handleFetchModels()}>
              {busy === "models" ? <Loader2 size={12} className="spin" /> : <RefreshCw size={12} />}
              <span>{fetched ? "重新读取" : "读取支持的模型"}</span>
            </button>
          </div>
        </div>

        {candidateIds.length > 6 && (
          <div className="model-filter">
            <Search size={13} />
            <input
              value={modelFilter}
              onChange={(e) => setModelFilter(e.target.value)}
              placeholder="筛选模型名或 ID…"
              spellCheck={false}
            />
            {modelFilter && (
              <button
                type="button"
                className="icon-btn sm"
                onClick={() => setModelFilter("")}
                aria-label="清空筛选"
              >
                <X size={12} />
              </button>
            )}
          </div>
        )}

        {candidateIds.length > 0 ? (
          <div className="agent-models-list">
            {shownIds.length === 0 ? (
              <p className="muted small">没有匹配的模型</p>
            ) : (
              shownIds.map((m) => {
                const lbl = formatModelLabel(m, modelNames[m]);
                return (
                  <label key={m} className="check model-opt" title={m}>
                    <input type="checkbox" checked={picked.includes(m)} onChange={() => togglePick(m)} />
                    <span className="model-opt-text">
                      <span>{lbl.primary}</span>
                      {lbl.secondary && <span className="model-opt-id">{lbl.secondary}</span>}
                    </span>
                  </label>
                );
              })
            )}
          </div>
        ) : (
          <p className="muted small">点击右上角「读取支持的模型」或手动添加模型名，即可在问答区快速切换。</p>
        )}
        {modelsErr && <p className="muted small">{modelsErr}</p>}

        <div className="key-row">
          <input
            value={extraModel}
            onChange={(e) => setExtraModel(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                addExtra();
              }
            }}
            placeholder="输入模型 ID 回车添加"
            spellCheck={false}
          />
          <button type="button" className="btn sm" disabled={!extraModel.trim()} onClick={addExtra}>
            添加
          </button>
        </div>
      </div>
    </div>
  );
}

export function AiSettingsSection() {
  const {
    agents,
    verifiedAgents,
    chatProviderId,
    providerOverrides,
    keyStatus,
    prefs,
    targetId,
    refreshAgents,
    selectChatProvider,
    saveProviderOverride,
    saveApiKey,
    savePrefs,
    getAllProviders,
    isProviderReady,
  } = useStore(
    useShallow((s) => ({
      agents: s.agents,
      verifiedAgents: s.verifiedAgents,
      chatProviderId: s.chatProviderId,
      providerOverrides: s.providerOverrides,
      keyStatus: s.keyStatus,
      prefs: s.prefs,
      targetId: s.settingsTargetId,
      refreshAgents: s.refreshAgents,
      selectChatProvider: s.selectChatProvider,
      saveProviderOverride: s.saveProviderOverride,
      saveApiKey: s.saveApiKey,
      savePrefs: s.savePrefs,
      getAllProviders: s.getAllProviders,
      isProviderReady: s.isProviderReady,
    })),
  );

  const allProviders = useMemo(
    () => getAllProviders(),
    [agents, verifiedAgents, providerOverrides, getAllProviders],
  );
  const [editId, setEditId] = useState<string>(() => targetId || chatProviderId || agents[0]?.kind || "deepseek");
  const [detecting, setDetecting] = useState(false);
  const [moreApiOpen, setMoreApiOpen] = useState(false);

  const [baseUrlInput, setBaseUrlInput] = useState("");
  const [modelInput, setModelInput] = useState("");
  const [keyInput, setKeyInput] = useState("");
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [testingConn, setTestingConn] = useState(false);
  const [connMsg, setConnMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const splitInitial = Boolean(prefs.translateProviderId && prefs.translateProviderId !== "follow");
  const [divisionOpen, setDivisionOpen] = useState(splitInitial);

  useEffect(() => {
    if (!targetId) return;
    setEditId(targetId);
    useStore.setState({ settingsTargetId: null });
  }, [targetId]);

  useEffect(() => {
    if (!allProviders.some((p) => p.id === editId)) {
      setEditId(chatProviderId || allProviders[0]?.id || "deepseek");
    }
  }, [allProviders, editId, chatProviderId]);

  useEffect(() => {
    const preset = CORE_PRESETS.find((p) => p.id === editId);
    if (!preset) return;
    const ov = providerOverrides[editId];
    setBaseUrlInput(ov?.baseUrl ?? preset.baseUrl);
    setModelInput(ov?.model ?? preset.model);
    setKeyInput("");
    setConnMsg(null);
    setShowAdvanced(preset.id === "custom");
  }, [editId, providerOverrides]);

  const sortedAgents = useMemo(() => {
    const rank = { ready: 1, needsLogin: 2, unknown: 3 } as const;
    return [...agents].sort((a, b) => {
      const aUse = a.kind === chatProviderId ? 0 : rank[a.login];
      const bUse = b.kind === chatProviderId ? 0 : rank[b.login];
      return aUse - bUse;
    });
  }, [agents, chatProviderId]);

  const { coreApi, extraApi } = useMemo(() => {
    const isCore = (p: ProviderConfig) =>
      p.id === chatProviderId ||
      p.id === editId ||
      !p.needsKey ||
      !!keyStatus[p.id] ||
      RECOMMENDED_API.has(p.id);
    return {
      coreApi: CORE_PRESETS.filter(isCore),
      extraApi: CORE_PRESETS.filter((p) => !isCore(p)),
    };
  }, [chatProviderId, editId, keyStatus]);

  const selectedProvider = allProviders.find((p) => p.id === editId) ?? allProviders[0];
  const selectedAgent =
    selectedProvider?.protocol === "cli" ? agents.find((a) => a.kind === selectedProvider.id) : undefined;
  const activePreset = CORE_PRESETS.find((p) => p.id === editId);

  const readyProviders = useMemo(
    () => allProviders.filter((p) => isProviderReady(p)),
    [allProviders, keyStatus, isProviderReady],
  );
  const chatBase = allProviders.find((p) => p.id === chatProviderId);
  const trTargetId =
    prefs.translateProviderId && prefs.translateProviderId !== "follow" ? prefs.translateProviderId : chatProviderId;
  const trTarget = allProviders.find((p) => p.id === trTargetId);
  const trSubModels = useMemo(() => {
    if (!trTarget) return [];
    if (trTarget.protocol === "cli") return trTarget.models ?? [];
    return Array.from(new Set([trTarget.model, ...(trTarget.models ?? [])])).filter(Boolean);
  }, [trTarget]);

  const mergedApiModels = (preset: ProviderConfig, m: string) => {
    const clean = m.trim();
    const curList = providerOverrides[preset.id]?.models ?? preset.models ?? [];
    if (!clean || curList.includes(clean)) return curList;
    return [clean, ...curList];
  };

  const handleSaveModelMeta = async () => {
    if (!activePreset) return;
    await saveProviderOverride(editId, {
      baseUrl: baseUrlInput.trim(),
      model: modelInput.trim(),
      models: mergedApiModels(activePreset, modelInput),
    });
    setConnMsg({ ok: true, text: "接口与模型名已保存" });
  };

  const handleTestModel = async () => {
    if (testingConn || !activePreset) return;
    setTestingConn(true);
    setConnMsg(null);
    try {
      await saveProviderOverride(editId, {
        baseUrl: baseUrlInput.trim(),
        model: modelInput.trim(),
        models: mergedApiModels(activePreset, modelInput),
      });
      if (keyInput.trim()) {
        await saveApiKey(editId, keyInput.trim());
        setKeyInput("");
      }
      const reply = await api.streamChat({
        requestId: crypto.randomUUID(),
        provider: {
          id: editId,
          protocol: activePreset.protocol,
          baseUrl: baseUrlInput.trim(),
          model: modelInput.trim(),
        },
        system: "Reply with one short word.",
        messages: [{ role: "user", content: "ping" }],
        maxTokens: 120,
      });
      setConnMsg({ ok: true, text: `连接可用 ✓ (${reply.trim().slice(0, 24) || "ok"})` });
    } catch (err) {
      setConnMsg({ ok: false, text: err instanceof Error ? err.message : "测试连接失败" });
    } finally {
      setTestingConn(false);
    }
  };

  const splitTranslate = Boolean(prefs.translateProviderId && prefs.translateProviderId !== "follow");
  const trSummaryName = trTarget
    ? `${trTarget.name}${prefs.translateModel ? ` · ${prefs.translateModel.split("/").pop()}` : ""}`
    : "未设置";

  const renderApiRow = (p: ProviderConfig) => {
    const configured = !p.needsKey || !!keyStatus[p.id];
    const isDef = chatProviderId === p.id;
    const tag = isDef ? "默认" : !p.needsKey ? "免 Key" : configured ? "已配" : "未配";
    const toneClass = isDef || !p.needsKey || configured ? "ok" : "";
    return (
      <button
        key={p.id}
        type="button"
        className={`ai-wb-item ${editId === p.id ? "on" : ""}`}
        onClick={() => setEditId(p.id)}
      >
        <span className="ai-wb-name clamp1">{p.name}</span>
        <span className={`ai-wb-tag ${toneClass}`}>{tag}</span>
      </button>
    );
  };

  return (
    <div className="settings-pane">
      <div className="ai-current-bar">
        <div className="s-row-meta">
          <span className="s-row-label ai-current-label">
            <span className={`ai-status-dot ${isProviderReady(chatBase) ? "ok" : "warn"}`} aria-hidden />
            <span>
              当前默认：<strong>{chatBase?.name ?? "未设置"}</strong>
            </span>
            <span className="muted small">
              {splitTranslate ? ` · 字幕翻译使用 ${trSummaryName}` : " · 管问答、导读与翻译"}
            </span>
          </span>
          {!isProviderReady(chatBase) && (
            <span className="error-text small">当前默认模型尚未验证或未配 API Key</span>
          )}
        </div>
        <button
          type="button"
          className="btn sm ghost"
          disabled={detecting}
          onClick={() => {
            setDetecting(true);
            void refreshAgents().finally(() => setDetecting(false));
          }}
        >
          <RefreshCw size={13} className={detecting ? "spin" : ""} /> {detecting ? "检测中…" : "刷新本机 AI"}
        </button>
      </div>

      <section className="s-group">
        <div className="s-card ai-workbench">
          <div className="ai-wb-nav">
            <div className="ai-group-h">本机 AI · 免 Key</div>
            {sortedAgents.length === 0 ? (
              <p className="muted small ai-list-empty">未检测到本机 CLI</p>
            ) : (
              sortedAgents.map((a) => {
                const p = allProviders.find((x) => x.id === a.kind);
                const st = CLI_STATUS[p?.login ?? a.login];
                const isDef = chatProviderId === a.kind;
                const tag = isDef ? "默认" : st.text;
                const toneClass = isDef || st.tone === "ok" ? "ok" : st.tone === "warn" ? "warn" : "";
                return (
                  <button
                    key={a.kind}
                    type="button"
                    className={`ai-wb-item ${editId === a.kind ? "on" : ""}`}
                    onClick={() => setEditId(a.kind)}
                  >
                    <span className="ai-wb-name clamp1">{AGENT_META[a.kind]?.name ?? a.kind}</span>
                    <span className={`ai-wb-tag ${toneClass}`}>{tag}</span>
                  </button>
                );
              })
            )}

            <div className="ai-group-h spaced">API 模型 · 按量付费</div>
            {coreApi.map(renderApiRow)}
            {extraApi.length > 0 && (
              <>
                <button
                  type="button"
                  className="link-btn ai-more-btn"
                  onClick={() => setMoreApiOpen((v) => !v)}
                >
                  <ChevronDown size={12} className={moreApiOpen ? "flip" : ""} />
                  <span>{moreApiOpen ? "收起其他 API" : `更多 API (${extraApi.length})`}</span>
                </button>
                {moreApiOpen && extraApi.map(renderApiRow)}
              </>
            )}
          </div>

          {selectedAgent && selectedProvider ? (
            <AgentDetailPanel
              agent={selectedAgent}
              provider={selectedProvider}
              isDefault={chatProviderId === selectedAgent.kind}
              onSetDefault={() => void selectChatProvider(selectedAgent.kind)}
            />
          ) : activePreset ? (
            <div className="ai-wb-detail">
              <div className="ms-head">
                <div>
                  <p className="ms-title">{activePreset.name}</p>
                  <p className="ai-sub-meta">
                    <span>{activePreset.needsKey ? "API Key 仅存本机系统钥匙串" : "本机运行服务，无需 API Key"}</span>
                    {activePreset.keyUrl && (
                      <a className="link-btn" href={activePreset.keyUrl} target="_blank" rel="noreferrer">
                        申请 Key <ExternalLink size={11} />
                      </a>
                    )}
                  </p>
                </div>

                <div className="row-tight">
                  <button
                    type="button"
                    className="btn sm"
                    disabled={testingConn}
                    onClick={() => void handleTestModel()}
                  >
                    {testingConn ? <Loader2 size={13} className="spin" /> : null}
                    <span>测试连接</span>
                  </button>
                  {chatProviderId === activePreset.id ? (
                    <span className="pill ok">
                      <Check size={12} /> 当前默认
                    </span>
                  ) : (
                    <button
                      type="button"
                      className="btn sm primary"
                      onClick={() => void selectChatProvider(activePreset.id)}
                    >
                      设为默认
                    </button>
                  )}
                </div>
              </div>

              {activePreset.needsKey ? (
                <KeyStatusRow
                  has={!!keyStatus[editId]}
                  value={keyInput}
                  onValue={setKeyInput}
                  placeholder={`输入 ${activePreset.name} API Key`}
                  onSave={async () => {
                    await saveApiKey(editId, keyInput.trim());
                    setKeyInput("");
                    setConnMsg({ ok: true, text: "API Key 已安全保存至系统钥匙串" });
                  }}
                  onDelete={async () => {
                    await saveApiKey(editId, "");
                    setConnMsg({ ok: true, text: "已清除保存的 API Key" });
                  }}
                />
              ) : (
                <p className="muted small">确保本机 Ollama 已启动即可直接测试或设为默认。</p>
              )}

              {connMsg && (
                <p className={connMsg.ok ? "ok-text small" : "error-text small"}>{connMsg.text}</p>
              )}

              <div className="row-between">
                <button type="button" className="link-btn" onClick={() => setShowAdvanced((v) => !v)}>
                  <span>高级设置（接口地址与模型名）</span>
                  <ChevronDown size={12} className={showAdvanced ? "flip" : ""} />
                </button>
              </div>

              {showAdvanced && (
                <div className="ai-advanced-panel">
                  <label>
                    <span>接口地址 (Base URL)</span>
                    <input
                      value={baseUrlInput}
                      onChange={(e) => setBaseUrlInput(e.target.value)}
                      placeholder="https://.../v1"
                    />
                  </label>
                  <label>
                    <span>模型名称</span>
                    <input
                      value={modelInput}
                      onChange={(e) => setModelInput(e.target.value)}
                      placeholder="如 deepseek-chat"
                    />
                  </label>
                  {activePreset.models && activePreset.models.length > 0 && (
                    <div className="model-chips">
                      {activePreset.models.map((m) => (
                        <button
                          key={m}
                          type="button"
                          className={`chip sm ${modelInput === m ? "on" : ""}`}
                          onClick={() => setModelInput(m)}
                        >
                          {m}
                        </button>
                      ))}
                    </div>
                  )}
                  <div className="row-end">
                    <button type="button" className="btn sm primary" onClick={() => void handleSaveModelMeta()}>
                      保存接口与模型名
                    </button>
                  </div>
                </div>
              )}
            </div>
          ) : null}
        </div>
      </section>

      <section className="s-group">
        <div className="s-disclosure">
          <button
            type="button"
            className="s-disclosure-head"
            aria-expanded={divisionOpen}
            onClick={() => setDivisionOpen((v) => !v)}
          >
            <div className="s-row-meta">
              <span className="s-row-label">翻译与分流设置</span>
              <span className="s-row-desc">为字幕翻译指定不同模型、调整翻译速度或开启自动精译</span>
            </div>
            <div className="s-disclosure-right">
              <span>
                {splitTranslate ? trSummaryName : "跟随默认"} · {prefs.translateQuality === "best" ? "精翻" : "快速"}
              </span>
              <ChevronDown size={14} className={divisionOpen ? "flip" : ""} />
            </div>
          </button>

          {divisionOpen && (
            <div className="s-disclosure-body">
              <div className="two">
                <label>
                  <span>默认问答与导读</span>
                  <select value={chatProviderId} onChange={(e) => void selectChatProvider(e.target.value)}>
                    {!readyProviders.some((p) => p.id === chatProviderId) && chatBase && (
                      <option value={chatBase.id}>{chatBase.name}（待验证/未配置）</option>
                    )}
                    {readyProviders.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                </label>

                <label>
                  <span>字幕批量翻译</span>
                  <select
                    value={prefs.translateProviderId || "follow"}
                    onChange={(e) => savePrefs({ translateProviderId: e.target.value, translateModel: "" })}
                  >
                    <option value="follow">跟随问答默认模型</option>
                    {prefs.translateProviderId &&
                      prefs.translateProviderId !== "follow" &&
                      !readyProviders.some((p) => p.id === prefs.translateProviderId) &&
                      trTarget && (
                        <option value={trTarget.id}>指定：{trTarget.name}（待验证/未配置）</option>
                      )}
                    {readyProviders.map((p) => (
                      <option key={p.id} value={p.id}>
                        指定：{p.name}
                      </option>
                    ))}
                  </select>
                </label>
              </div>

              {prefs.translateProviderId && prefs.translateProviderId !== "follow" && trTarget && (
                <label>
                  <span>翻译专用子模型</span>
                  <select
                    value={prefs.translateModel || ""}
                    onChange={(e) => savePrefs({ translateModel: e.target.value })}
                  >
                    <option value="">跟随「{trTarget.name}」的默认模型</option>
                    {trSubModels.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                </label>
              )}

              <div className="s-row-inline ai-tr-inline">
                <div className="ai-tr-controls">
                  <span className="s-row-label">翻译模式</span>
                  <div className="seg-control" role="radiogroup" aria-label="翻译方式">
                    <button
                      type="button"
                      role="radio"
                      aria-checked={prefs.translateQuality !== "best"}
                      className={prefs.translateQuality === "fast" ? "on" : ""}
                      onClick={() => savePrefs({ translateQuality: "fast" })}
                      title="一遍结合上下文与术语表翻完，速度最快"
                    >
                      快速
                    </button>
                    <button
                      type="button"
                      role="radio"
                      aria-checked={prefs.translateQuality === "best"}
                      className={prefs.translateQuality === "best" ? "on" : ""}
                      onClick={() => savePrefs({ translateQuality: "best" })}
                      title="翻完再通读润色一遍，更自然"
                    >
                      精翻
                    </button>
                  </div>
                </div>
                <label className="check" title="开启后拿到外文字幕会自动发起翻译">
                  <input
                    type="checkbox"
                    checked={prefs.autoTranslateOnTranscript}
                    onChange={(e) => savePrefs({ autoTranslateOnTranscript: e.target.checked })}
                  />
                  <span>拿到外文字幕后自动精译</span>
                </label>
              </div>
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
