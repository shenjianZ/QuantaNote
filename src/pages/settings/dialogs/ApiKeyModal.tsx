import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Modal } from "../../../components/common/Modal";
import { addAiApiKey, deleteAiApiKey, listAiApiKeys, selectAiApiKey, type AiApiKeyInfo } from "../../../services/tauriCommands";
import { SecondaryButton, inputClass } from "../ui";

interface ApiKeyModalProps {
  open: boolean;
  onClose: () => void;
  onChanged: () => Promise<void>;
}

export function ApiKeyModal({ open, onClose, onChanged }: ApiKeyModalProps) {
  const { t } = useTranslation(["settings", "common"]);
  const [keys, setKeys] = useState<AiApiKeyInfo[]>([]);
  const [name, setName] = useState("");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!open) { setSecret(""); return; }
    let active = true;
    setName(""); setSecret(""); setKeys([]); setError(""); setLoading(true); setLoaded(false);
    void listAiApiKeys().then((result) => { if (active) { setKeys(result); setLoaded(true); } })
      .catch((reason) => { if (active) setError(String(reason)); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [open]);

  async function perform(action: () => Promise<void>, clearInputs = false) {
    if (busy) return;
    setBusy(true); setError("");
    try {
      await action();
      if (clearInputs) { setName(""); setSecret(""); }
      try { setKeys(await listAiApiKeys()); }
      catch (reason) { setLoaded(false); setKeys([]); throw reason; }
      await onChanged();
    } catch (reason) { setError(String(reason).replace(/^Error:?\s*/i, "")); }
    finally { setBusy(false); }
  }

  let nextKeyNumber = 1;
  while (keys.some((key) => key.name === t("settings:ai.apiKeyDefaultName", { count: nextKeyNumber }))) nextKeyNumber++;

  return (
    <Modal open={open} onClose={onClose} title={t("settings:ai.apiKeyTitle")} maxWidth="max-w-lg">
      <div className="space-y-4" data-testid="api-key-modal">
        <p className="text-xs leading-relaxed text-[var(--muted)]">{t("settings:ai.apiKeyHint")}</p>
        {loading ? <p className="text-sm text-[var(--muted)]">{t("common:buttons.loading")}</p> : (
          <div className="max-h-56 space-y-2 overflow-auto" data-testid="ai-api-key-list">
            {keys.length === 0 && !error && <p className="text-sm text-[var(--muted)]">{t("settings:ai.apiKeyEmpty")}</p>}
            {keys.map((key) => (
              <div key={key.id} className="flex flex-wrap items-center gap-2 rounded-xl border border-[var(--line)] px-3 py-2" data-testid="ai-api-key-item">
                <span className="min-w-0 flex-1 break-words text-sm text-[var(--text)]">{key.id === "api-key" ? t("settings:ai.apiKeyLegacy") : key.name}</span>
                {key.active ? <span className="text-xs text-[var(--accent)]">{t("settings:ai.apiKeyActive")}</span> : (
                  <SecondaryButton disabled={busy} onClick={() => void perform(() => selectAiApiKey(key.id))}>{t("settings:ai.apiKeySelect")}</SecondaryButton>
                )}
                <SecondaryButton disabled={busy} onClick={() => {
                  if (window.confirm(t("settings:ai.apiKeyDeleteConfirm", { name: key.id === "api-key" ? t("settings:ai.apiKeyLegacy") : key.name }))) void perform(() => deleteAiApiKey(key.id));
                }}>{t("common:buttons.delete")}</SecondaryButton>
              </div>
            ))}
          </div>
        )}
        {error && <p role="alert" className="break-words text-sm text-[var(--danger)]">{error}</p>}
        <div className="space-y-3 border-t border-[var(--line)] pt-3">
          <label className="block text-xs text-[var(--muted)]">{t("settings:ai.apiKeyName")}
            <input className={`${inputClass} mt-1`} value={name} maxLength={60} data-testid="ai-api-key-name" onChange={(event) => setName(event.currentTarget.value)} />
          </label>
          <label className="block text-xs text-[var(--muted)]">{t("settings:data.aiApiKey")}
            <input className={`${inputClass} mt-1`} data-testid="ai-summary-api-key" type="password" autoComplete="off" value={secret} placeholder={t("settings:data.aiApiKeyPlaceholder")} onChange={(event) => setSecret(event.currentTarget.value)} />
          </label>
          <div className="flex justify-end gap-2">
            <SecondaryButton onClick={onClose}>{t("common:buttons.close")}</SecondaryButton>
            <button className="rounded-full bg-[var(--accent)] px-3 py-1.5 text-xs font-medium text-white disabled:opacity-50" type="button" data-testid="ai-summary-save-key-btn" disabled={busy || loading || !loaded || !secret.trim()} onClick={() => void perform(() => addAiApiKey(name.trim() || t("settings:ai.apiKeyDefaultName", { count: nextKeyNumber }), secret), true)}>{t("settings:ai.apiKeyAdd")}</button>
          </div>
        </div>
      </div>
    </Modal>
  );
}
