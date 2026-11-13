import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, CheckCircle, Loader2, RefreshCw, Save, Trash2 } from "lucide-react";
import {
  clearWebdavSyncPassword,
  getWebdavSyncConfig,
  saveWebdavSyncPassword,
  testWebdavSyncConnection,
  updateWebdavSyncConfig,
  type WebdavSyncConfig,
} from "../../services/tauriCommands";
import { useToastStore } from "../../stores/toastStore";

const inputClass =
    "w-full rounded-xl border border-[var(--line)] bg-[var(--field)] px-4 py-2.5 text-sm text-[var(--text)] outline-none focus:border-[var(--accent)]";

/** WebDAV 真同步连接配置卡（地址/账号存 SQLite，应用密码存系统凭据库）。 */
export function WebdavConfigCard() {
    const { t } = useTranslation(["sync", "common"]);
    const [config, setConfig] = useState<WebdavSyncConfig | null>(null);
    const [password, setPassword] = useState("");
    const [saving, setSaving] = useState(false);
    const [testing, setTesting] = useState(false);
    const [testResult, setTestResult] = useState<boolean | null>(null);

    useEffect(() => {
        getWebdavSyncConfig()
            .then(setConfig)
            .catch(() => setConfig({ endpoint: "", username: "", remote_dir: "", password_configured: false }));
    }, []);

    async function handleSave() {
        if (!config) return;
        setSaving(true);
        try {
            if (password.trim()) {
                await saveWebdavSyncPassword(password.trim());
            }
            const saved = await updateWebdavSyncConfig({
                endpoint: config.endpoint,
                username: config.username,
                remote_dir: config.remote_dir,
                password_configured: config.password_configured || Boolean(password.trim()),
            });
            setConfig(saved);
            setPassword("");
            useToastStore.getState().addToast("success", t("sync:webdavSaved"));
        } catch (error) {
            useToastStore.getState().addToast("error", String(error));
        } finally {
            setSaving(false);
        }
    }

    async function handleTest() {
        setTesting(true);
        setTestResult(null);
        try {
            const result = await testWebdavSyncConnection();
            setTestResult(result);
        } catch {
            setTestResult(false);
        } finally {
            setTesting(false);
        }
    }

    async function handleClearPassword() {
        if (!window.confirm(t("sync:webdavClearPassword") + "?")) return;
        try {
            await clearWebdavSyncPassword();
            setConfig((current) => (current ? { ...current, password_configured: false } : current));
            useToastStore.getState().addToast("success", t("sync:webdavPasswordCleared"));
        } catch (error) {
            useToastStore.getState().addToast("error", String(error));
        }
    }

    if (!config) {
        return (
            <div className="space-y-2">
                <div className="text-sm font-medium text-[var(--text)]">{t("sync:backendWebdav")}</div>
                <div className="rounded-xl bg-[var(--field)] px-4 py-3 text-sm text-[var(--muted)]">
                    <Loader2 className="mr-2 inline h-4 w-4 animate-spin" />
                    {t("common:buttons.loading", { defaultValue: "加载中..." })}
                </div>
            </div>
        );
    }

    return (
        <div className="space-y-3" data-testid="webdav-config-card">
            <div className="text-sm font-medium text-[var(--text)]">{t("sync:backendWebdav")}</div>
            <p className="text-xs text-[var(--muted)]">{t("sync:backendDesc")}</p>

            <div className="space-y-1.5">
                <label className="text-xs text-[var(--muted)]">{t("sync:webdavEndpoint")}</label>
                <input
                    data-testid="webdav-endpoint-input"
                    type="url"
                    className={inputClass}
                    value={config.endpoint}
                    placeholder={t("sync:webdavEndpointPlaceholder")}
                    onChange={(e) => setConfig({ ...config, endpoint: e.target.value })}
                />
            </div>

            <div className="grid gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                    <label className="text-xs text-[var(--muted)]">{t("sync:webdavUsername")}</label>
                    <input
                        data-testid="webdav-username-input"
                        type="text"
                        className={inputClass}
                        value={config.username}
                        onChange={(e) => setConfig({ ...config, username: e.target.value })}
                    />
                </div>
                <div className="space-y-1.5">
                    <label className="text-xs text-[var(--muted)]">{t("sync:webdavRemoteDir")}</label>
                    <input
                        data-testid="webdav-remote-dir-input"
                        type="text"
                        className={inputClass}
                        value={config.remote_dir}
                        placeholder="quantanote-sync"
                        onChange={(e) => setConfig({ ...config, remote_dir: e.target.value })}
                    />
                </div>
            </div>

            <div className="space-y-1.5">
                <label className="text-xs text-[var(--muted)]">{t("sync:webdavPassword")}</label>
                <input
                    data-testid="webdav-password-input"
                    type="password"
                    className={inputClass}
                    value={password}
                    placeholder={config.password_configured ? t("sync:webdavPasswordConfigured") : ""}
                    onChange={(e) => setPassword(e.target.value)}
                />
            </div>

            <div className="flex flex-wrap items-center gap-2">
                <button
                    data-testid="webdav-save-btn"
                    type="button"
                    disabled={saving || !config.endpoint.trim()}
                    onClick={handleSave}
                    className="flex items-center gap-1.5 rounded-xl bg-[var(--accent)] px-3.5 py-2 text-xs text-white hover:opacity-90 disabled:opacity-50"
                >
                    {saving ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Save className="h-3.5 w-3.5" />}
                    {t("sync:webdavSaveBtn")}
                </button>
                <button
                    data-testid="webdav-test-btn"
                    type="button"
                    disabled={testing || !config.password_configured}
                    onClick={handleTest}
                    className="flex items-center gap-1.5 rounded-xl border border-[var(--line)] px-3.5 py-2 text-xs text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)] disabled:opacity-50"
                    title={!config.password_configured ? t("sync:webdavPassword") : undefined}
                >
                    {testing ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <RefreshCw className="h-3.5 w-3.5" />}
                    {t("sync:webdavTestBtn")}
                </button>
                {config.password_configured && (
                    <button
                        data-testid="webdav-clear-password-btn"
                        type="button"
                        onClick={handleClearPassword}
                        className="flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs text-red-400 hover:bg-red-500/10"
                    >
                        <Trash2 className="h-3.5 w-3.5" />
                        {t("sync:webdavClearPassword")}
                    </button>
                )}
            </div>

            {testResult !== null && (
                <div
                    data-testid="webdav-test-result"
                    className={`flex items-center gap-1.5 text-xs ${testResult ? "text-green-400" : "text-red-400"}`}
                >
                    {testResult ? <CheckCircle className="h-3.5 w-3.5" /> : <AlertCircle className="h-3.5 w-3.5" />}
                    {testResult ? t("sync:webdavTestSuccess") : t("sync:webdavTestFailed")}
                </div>
            )}
        </div>
    );
}
