import React, { useRef, useState } from "react";

import { Button } from "../components/primitives";
import "../components/screen.css";
import { ipcBackend, type ScanProgress, type ScanSummary, type WizardBackend } from "./backend";
import type { ChannelType } from "./backend";
import "./wizard.css";
import { t } from "../i18n/en";

export type WizardStep = 1 | 2 | 3 | 4;

export interface WizardState {
    step: WizardStep;
    consentGiven: boolean;
    scanComplete: boolean;
    scanCounts: ScanSummary;
    scanCancelled: boolean;
    scanError: string | null;
    channelConfigured: boolean;
    channelType: ChannelType | null;
    /** The field(s) the chosen channel needs: log path, webhook URL or bot token (+ chat id). */
    channelValue: string;
    channelChatId: string;
    channelTested: boolean;
    channelError: string | null;
    monitoringStarted: boolean;
}

export interface WizardProps {
    onComplete?: (state: WizardState) => void;
    /** Defaults to the real socket; tests pass their own. */
    backend?: WizardBackend;
}

const EMPTY_SCAN: ScanSummary = { agents: 0, sensors: 0, gaps: 0 };

export function Wizard({ onComplete, backend = ipcBackend }: WizardProps) {
    const [state, setState] = useState<WizardState>({
        step: 1,
        consentGiven: false,
        scanComplete: false,
        scanCounts: EMPTY_SCAN,
        scanCancelled: false,
        scanError: null,
        channelConfigured: false,
        channelType: null,
        channelValue: "",
        channelChatId: "",
        channelTested: false,
        channelError: null,
        monitoringStarted: false,
    });

    const next = () => {
        setState(prev => {
            const nextStep = (prev.step + 1) as WizardStep;
            if (nextStep > 4) {
                onComplete?.(prev);
                return prev;
            }
            return { ...prev, step: nextStep };
        });
    };

    const prev = () => {
        setState(prev => {
            if (prev.step <= 1) return prev;
            return { ...prev, step: (prev.step - 1) as WizardStep };
        });
    };

    const update = (patch: Partial<WizardState>) => {
        setState(prev => ({ ...prev, ...patch }));
    };

    // Step 3 is the only skippable one; step 2 is not, because the counts on step 4 and the
    // "monitoring" line are claims about a scan that has to have happened.
    const canProceed = () => {
        switch (state.step) {
            case 1: return state.consentGiven;
            case 2: return state.scanComplete || state.scanCancelled;
            case 3: return true;
            case 4: return true;
            default: return false;
        }
    };

    return (
        <div className="ah-screen ah-wizard">
            <h1 className="ah-screen-title">{t("wizard.first_run_wizard")}</h1>

            <nav aria-label={t("wizard.wizard_progress")} className="ah-wizard-progress">
                {([1, 2, 3, 4] as WizardStep[]).map(s => (
                    <span
                        key={s}
                        aria-current={state.step === s ? "step" : undefined}
                        className={`ah-wizard-dot${state.step === s ? " is-current" : state.step > s ? " is-done" : ""}`}
                    >
                        {s}
                    </span>
                ))}
            </nav>

            <div className="ah-wizard-body">
                {state.step === 1 && <Step1Consent state={state} update={update} />}
                {state.step === 2 && <Step2Scan state={state} update={update} backend={backend} />}
                {state.step === 3 && <Step3Channel state={state} update={update} backend={backend} />}
                {state.step === 4 && <Step4Summary state={state} />}
            </div>

            <div className="ah-wizard-actions">
                <Button variant="secondary" onClick={prev} disabled={state.step === 1}>
                    {t("wizard.back")}</Button>
                <div className="ah-wizard-forward">
                    {state.step === 3 && (
                        <Button variant="quiet" onClick={next}>
                            {t("wizard.skip")}</Button>
                    )}
                    <Button variant="primary" onClick={next} disabled={!canProceed()}>
                        {state.step === 4 ? t("daemonnotice.start_monitoring") : t("wizard.next")}
                    </Button>
                </div>
            </div>
        </div>
    );
}

// Step 1: Consent
function Step1Consent({ state, update }: { state: WizardState; update: (p: Partial<WizardState>) => void }) {
    return (
        <div className="ah-wizard-step">
            <h2 className="ah-section-title">{t("wizard.what_agenthound_watches")}</h2>
            <p>
                {t("wizard.agenthound_monitors_ai_coding_agents_claude_code_codex_cursor_etc_for_su")}</p>
            <h3 className="ah-wizard-subtitle">{t("wizard.what_it_never_stores")}</h3>
            <ul>
                <li>{t("wizard.secret_values_api_keys_passwords_tokens_redacted_before_storage")}</li>
                <li>{t("wizard.file_contents_only_metadata_and_hashes")}</li>
                <li>{t("wizard.network_payloads_only_destination_and_size")}</li>
            </ul>
            <h3 className="ah-wizard-subtitle">{t("wizard.what_it_never_sends")}</h3>
            <ul>
                <li>{t("wizard.no_telemetry_no_analytics_no_phone_home")}</li>
                <li>{t("wizard.no_account_creation_no_email_required")}</li>
                <li>{t("wizard.alerts_go_only_to_sinks_you_configure")}</li>
            </ul>
            <label className="ah-wizard-consent">
                <input
                    type="checkbox"
                    checked={state.consentGiven}
                    onChange={e => update({ consentGiven: e.target.checked })}
                />
                {t("wizard.i_understand_and_consent_to_agenthound_monitoring_on_this_machine")}</label>
        </div>
    );
}

// Step 2: Scan — a real COLD pass, cancellable, with whatever progress the daemon reports.
function Step2Scan({
    state,
    update,
    backend,
}: {
    state: WizardState;
    update: (p: Partial<WizardState>) => void;
    backend: WizardBackend;
}) {
    const [busy, setBusy] = useState(false);
    const [progress, setProgress] = useState<ScanProgress | null>(null);
    // A scan that was cancelled or unmounted must not write its counts into the next one.
    const run = useRef(0);

    const startScan = async () => {
        const id = ++run.current;
        setBusy(true);
        setProgress(null);
        update({ scanError: null, scanCancelled: false });
        try {
            const summary = await backend.startScan(p => {
                if (run.current === id) setProgress(p);
            });
            if (run.current !== id) return;
            update({ scanComplete: true, scanCounts: summary });
        } catch (error) {
            if (run.current !== id) return;
            update({ scanError: String(error) });
        } finally {
            if (run.current === id) setBusy(false);
        }
    };

    const cancelScan = async () => {
        run.current++;
        setBusy(false);
        try {
            await backend.cancelScan();
            update({ scanCancelled: true });
        } catch (error) {
            update({ scanError: String(error) });
        }
    };

    return (
        <div className="ah-wizard-step">
            <h2 className="ah-section-title">{t("wizard.initial_scan")}</h2>
            <p>
                {t("wizard.agenthound_will_scan_your_machine_for_installed_ai_agents_sensors_and_co")}</p>

            {!state.scanComplete && !busy && (
                <Button variant="primary" onClick={startScan}>
                    {state.scanCancelled ? t("wizard.re_run_scan") : t("wizard.start_scan")}
                </Button>
            )}

            {busy && (
                <div>
                    <div className="ah-wizard-track">
                        <div
                            className="ah-wizard-fill"
                            style={{
                                width: progress && progress.total > 0 ? `${Math.min(100, Math.round((progress.scanned / progress.total) * 100))}%` : "100%",
                            }}
                        />
                    </div>
                    <span>
                        {progress
                            ? t("wizard.done_of_total_scanned", {
                                  done: progress.scanned,
                                  total: progress.total,
                              })
                            : t("wizard.scanning")}
                    </span>
                    <Button variant="quiet" className="ah-wizard-cancel" onClick={cancelScan}>
                        {t("wizard.cancel")}</Button>
                </div>
            )}

            {state.scanError && (
                <p role="alert" className="ah-banner">
                    {t("wizard.the_scan_did_not_run")}{state.scanError}
                </p>
            )}

            {state.scanComplete && (
                <div className="ah-wizard-box">
                    <p><strong>{t("wizard.agents_found")}</strong> {state.scanCounts.agents}</p>
                    <p><strong>{t("wizard.sensors_active")}</strong> {state.scanCounts.sensors}</p>
                    <p><strong>{t("wizard.gaps_detected")}</strong> {state.scanCounts.gaps}</p>
                </div>
            )}

            {state.scanCancelled && !busy && (
                <p className="ah-wizard-warn">
                    {t("wizard.scan_cancelled_coverage_stays_incomplete_until_a_scan_finishes_you_can_r")}</p>
            )}
        </div>
    );
}

// Step 3: Alert channel (skippable)
function Step3Channel({
    state,
    update,
    backend,
}: {
    state: WizardState;
    update: (p: Partial<WizardState>) => void;
    backend: WizardBackend;
}) {
    const [testing, setTesting] = useState(false);

    // Picking a channel no longer writes anything: §3.2's value is part of the write, so the
    // step asks for it and `sendTest` saves the channel before testing it (T-147).
    const selectChannel = (type: ChannelType | null) => {
        update({
            channelType: type,
            channelValue: "",
            channelChatId: "",
            channelConfigured: false,
            channelTested: false,
            channelError: null,
        });
    };

    const sendTest = async () => {
        if (state.channelType === null) return;
        if (state.channelType === "telegram" && state.channelChatId.trim() === "") {
            update({
                channelError: t("wizard.telegram_needs_a_chat_id_as_well_as_the_bot_token"),
                channelTested: false,
            });
            return;
        }
        setTesting(true);
        update({ channelError: null });
        try {
            await backend.saveChannel(state.channelType, state.channelValue, state.channelChatId);
            await backend.testChannel(state.channelType);
            update({ channelConfigured: true, channelTested: true });
        } catch (error) {
            update({ channelConfigured: false, channelError: String(error) });
        } finally {
            setTesting(false);
        }
    };

    const valueLabel =
        state.channelType === "file"
            ? t("wizard.alert_log_path")
            : state.channelType === "telegram"
              ? t("wizard.bot_token")
              : t("wizard.webhook_url");

    const channels: { type: ChannelType | null; label: string }[] = [
        { type: null, label: t("wizard.skip_no_alerts") },
        { type: "file", label: t("wizard.file_sink_local_jsonl") },
        { type: "slack", label: t("wizard.slack_webhook") },
        { type: "telegram", label: t("wizard.telegram_bot") },
        { type: "webhook", label: t("wizard.generic_webhook") },
    ];

    return (
        <div className="ah-wizard-step">
            <h2 className="ah-section-title">{t("wizard.alert_channel_optional")}</h2>
            <p>
                {t("wizard.choose_one_alert_sink_you_can_add_more_later_in_settings_this_step_is_sk")}</p>

            <div className="ah-wizard-channels">
                {channels.map(ch => (
                    <label key={ch.label} className="ah-wizard-choice">
                        <input
                            type="radio"
                            name="channel"
                            checked={state.channelType === ch.type}
                            onChange={() => selectChannel(ch.type)}
                        />
                        {ch.label}
                    </label>
                ))}
            </div>

            {state.channelType !== null && (
                <div className="ah-wizard-channel-form">
                    <label className="ah-wizard-field">
                        {valueLabel}
                        <input
                            type="text"
                            value={state.channelValue}
                            onChange={event => update({ channelValue: event.target.value })}
                            disabled={testing}
                        />
                    </label>
                    {state.channelType === "telegram" && (
                        <label className="ah-wizard-field">
                            {t("wizard.chat_id")}<input
                                type="text"
                                value={state.channelChatId}
                                onChange={event => update({ channelChatId: event.target.value })}
                                disabled={testing}
                            />
                        </label>
                    )}
                    <Button variant="primary" onClick={sendTest} disabled={testing}>
                        {testing ? t("wizard.sending") : t("wizard.send_test_alert")}
                    </Button>
                    {state.channelTested && <span className="ah-wizard-ok">{t("wizard.test_sent")}</span>}
                </div>
            )}

            {state.channelError && (
                <p role="alert" className="ah-banner">
                    {state.channelError}
                </p>
            )}
        </div>
    );
}

// Step 4: Summary — only claims monitoring when a scan actually finished.
function Step4Summary({ state }: { state: WizardState }) {
    return (
        <div className="ah-wizard-step">
            <h2 className="ah-section-title">{t("wizard.summary")}</h2>
            <div className="ah-wizard-box">
                <p><strong>{t("wizard.agents_found")}</strong> {state.scanComplete ? state.scanCounts.agents : t("wizard.unknown_scan_cancelled")}</p>
                <p><strong>{t("wizard.sensors_active")}</strong> {state.scanComplete ? state.scanCounts.sensors : t("wizard.unknown_scan_cancelled")}</p>
                <p><strong>{t("wizard.gaps_detected")}</strong> {state.scanComplete ? state.scanCounts.gaps : t("wizard.unknown_scan_cancelled")}</p>
                <p><strong>{t("wizard.alert_channel")}</strong> {state.channelType || t("wizard.none_skipped")}</p>
                <p><strong>{t("wizard.channel_tested")}</strong> {state.channelTested ? t("wizard.yes") : t("wizard.no")}</p>
            </div>
            <h3 className="ah-wizard-subtitle">{t("wizard.coverage_limits")}</h3>
            <ul>
                <li>{t("wizard.only_agents_started_through_agenthound_proxy_are_monitored")}</li>
                <li>{t("wizard.sensors_require_appropriate_permissions_some_may_be_degraded")}</li>
                <li>{t("wizard.canary_tokens_detect_exfiltration_but_not_prevent_it")}</li>
            </ul>
            {state.scanComplete ? (
                <p className="ah-wizard-ok">
                    {t("wizard.monitoring_now_active")}</p>
            ) : (
                <p className="ah-wizard-warn">
                    {t("wizard.not_monitoring_yet_the_scan_did_not_finish_so_coverage_is_incomplete")}</p>
            )}
        </div>
    );
}
