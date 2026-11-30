import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, CheckCircle, Loader2, RefreshCw, Save, Trash2 } from "lucide-react";
import {
  clearWebdavSyncPassword,
  getWebdavSyncConfig,
  getWebdavSyncSnapshots,
  saveWebdavSyncPassword,
  testWebdavSyncConnection,
  updateWebdavSyncConfig,
  type WebdavSnapshotEntry,
  type WebdavSyncConfig,
} from "../../services/tauriCommands";
import { useToastStore } from "../../stores/toastStore";
import { useSyncStore } from "../../stores/syncStore";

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
    const [testError, setTestError] = useState("");
    const [snapshots, setSnapshots] = useState<WebdavSnapshotEntry[] | null>(null);

    useEffect(() => {
        getWebdavSyncConfig()
            .then(setConfig)
            .catch(() =>
                setConfig({
                    endpoint: "",
                    username: "",
                    remote_dir: "",
                    password_configured: false,
                    accept_invalid_certs: false,
                }),
            );
    }, []);

    // 快照历史：已配置密码时拉取（失败静默，仅显示为空）
    useEffect(() => {
        if (!config?.password_configured) {
            setSnapshots(null);
            return;
        }
        getWebdavSyncSnapshots()
            .then(setSnapshots)
            .catch(() => setSnapshots([]));
    }, [config?.password_configured, config?.endpoint]);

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
                accept_invalid_certs: Boolean(config.accept_invalid_certs),
            });
            setConfig(saved);
            setPassword("");
            // 刷新 syncStore 配置镜像并重评估自动同步定时器
            void useSyncStore.getState().refreshWebdavConfig();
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
        setTestError("");
        try {
            const result = await testWebdavSyncConnection();
            setTestResult(result);
        } catch (error) {
            setTestResult(false);
            setTestError(String(error).replace(/^Error:?\s*/i, ""));
        } finally {
            setTesting(false);
        }
    }

    async function handleClearPassword() {
        if (!window.confirm(t("sync:webdavClearPassword") + "?")) return;
        try {
            await clearWebdavSyncPassword();
            setConfig((current) => (current ? { ...current, password_configured: false } : current));
            // 密码清除后自动同步条件不再满足，重评估定时器
            void useSyncStore.getState().refreshWebdavConfig();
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

            <label
                data-testid="webdav-accept-certs-row"
                className="flex cursor-pointer items-start gap-2.5 rounded-xl bg-[var(--field)] px-3.5 py-2.5"
            >
                <input
                    data-testid="webdav-accept-certs-toggle"
                    type="checkbox"
                    className="mt-0.5 h-4 w-4 accent-[var(--accent)]"
                    checked={Boolean(config.accept_invalid_certs)}
                    onChange={(e) => setConfig({ ...config, accept_invalid_certs: e.target.checked })}
                />
                <span>
                    <span className="block text-xs font-medium text-[var(--text)]">
                        {t("sync:webdavAcceptInvalidCerts")}
                    </span>
                    <span className="block text-[10px] leading-4 text-[var(--muted)]">
                        {t("sync:webdavAcceptInvalidCertsDesc")}
                    </span>
                </span>
            </label>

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
                    className={`flex flex-col gap-0.5 text-xs ${testResult ? "text-green-400" : "text-red-400"}`}
                >
                    <span className="flex items-center gap-1.5">
                        {testResult ? <CheckCircle className="h-3.5 w-3.5" /> : <AlertCircle className="h-3.5 w-3.5" />}
                        {testResult ? t("sync:webdavTestSuccess") : t("sync:webdavTestFailed")}
                    </span>
                    {!testResult && testError && (
                        <span className="pl-5 text-[10px] leading-4 opacity-80" data-testid="webdav-test-error">
                            {testError}
                        </span>
                    )}
                </div>
            )}
            {snapshots && snapshots.length > 0 && (
                <div className="rounded-xl bg-[var(--field)] px-3 py-2 text-xs text-[var(--muted)]" data-testid="webdav-snapshot-history">
                    <div className="font-medium text-[var(--text)]">
                        {t("sync:webdavSnapshotTitle", { count: snapshots.length })}
                    </div>
                    <div className="mt-1">{t("sync:webdavSnapshotLatest", { time: snapshots[0]?.created_at ?? "" })}</div>
                </div>
            )}
        </div>
    );
}
