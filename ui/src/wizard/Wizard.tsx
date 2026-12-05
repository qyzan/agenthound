import React, { useRef, useState } from "react";

import { ipcBackend, type ScanProgress, type ScanSummary, type WizardBackend } from "./backend";
import type { ChannelType } from "./backend";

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
        <div style={{ padding: "2rem", fontFamily: "system-ui", maxWidth: "640px", margin: "0 auto" }}>
            <h1 style={{ fontSize: "1.5rem", marginBottom: "1.5rem" }}>First-run wizard</h1>

            <nav aria-label="Wizard progress" style={{ marginBottom: "2rem" }}>
                {([1, 2, 3, 4] as WizardStep[]).map(s => (
                    <span
                        key={s}
                        aria-current={state.step === s ? "step" : undefined}
                        style={{
                            display: "inline-block",
                            width: "2rem",
                            height: "2rem",
                            borderRadius: "50%",
                            textAlign: "center",
                            lineHeight: "2rem",
                            marginRight: "0.5rem",
                            backgroundColor: state.step === s ? "#007bff" : state.step > s ? "#28a745" : "#e0e0e0",
                            color: state.step >= s ? "white" : "#666",
                            fontWeight: "bold",
                        }}
                    >
                        {s}
                    </span>
                ))}
            </nav>

            <div style={{ minHeight: "300px" }}>
                {state.step === 1 && <Step1Consent state={state} update={update} />}
                {state.step === 2 && <Step2Scan state={state} update={update} backend={backend} />}
                {state.step === 3 && <Step3Channel state={state} update={update} backend={backend} />}
                {state.step === 4 && <Step4Summary state={state} />}
            </div>

            <div style={{ marginTop: "2rem", display: "flex", justifyContent: "space-between" }}>
                <button
                    onClick={prev}
                    disabled={state.step === 1}
                    style={{ padding: "0.5rem 1rem", cursor: state.step === 1 ? "not-allowed" : "pointer" }}
                >
                    Back
                </button>
                <div>
                    {state.step === 3 && (
                        <button
                            onClick={next}
                            style={{ padding: "0.5rem 1rem", marginRight: "0.5rem", cursor: "pointer" }}
                        >
                            Skip
                        </button>
                    )}
                    <button
                        onClick={next}
                        disabled={!canProceed()}
                        style={{ padding: "0.5rem 1rem", cursor: canProceed() ? "pointer" : "not-allowed" }}
                    >
                        {state.step === 4 ? "Start monitoring" : "Next"}
                    </button>
                </div>
            </div>
        </div>
    );
}

// Step 1: Consent
function Step1Consent({ state, update }: { state: WizardState; update: (p: Partial<WizardState>) => void }) {
    return (
        <div>
            <h2 style={{ fontSize: "1.25rem", marginBottom: "1rem" }}>What Agenthound watches</h2>
            <p style={{ marginBottom: "1rem" }}>
                Agenthound monitors AI coding agents (Claude Code, Codex, Cursor, etc.) for
                suspicious behavior: credential access, egress to unknown endpoints,
                configuration changes, and unusual process spawning.
            </p>
            <h3 style={{ fontSize: "1.1rem", marginBottom: "0.5rem" }}>What it never stores</h3>
            <ul style={{ marginBottom: "1rem" }}>
                <li>Secret values (API keys, passwords, tokens) — redacted before storage</li>
                <li>File contents — only metadata and hashes</li>
                <li>Network payloads — only destination and size</li>
            </ul>
            <h3 style={{ fontSize: "1.1rem", marginBottom: "0.5rem" }}>What it never sends</h3>
            <ul style={{ marginBottom: "1.5rem" }}>
                <li>No telemetry, no analytics, no phone-home</li>
                <li>No account creation, no email required</li>
                <li>Alerts go only to sinks you configure</li>
            </ul>
            <label style={{ display: "flex", alignItems: "center", cursor: "pointer" }}>
                <input
                    type="checkbox"
                    checked={state.consentGiven}
                    onChange={e => update({ consentGiven: e.target.checked })}
                    style={{ marginRight: "0.5rem" }}
                />
                I understand and consent to Agenthound monitoring on this machine
            </label>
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
        <div>
            <h2 style={{ fontSize: "1.25rem", marginBottom: "1rem" }}>Initial scan</h2>
            <p style={{ marginBottom: "1rem" }}>
                Agenthound will scan your machine for installed AI agents, sensors, and
                configuration. This takes a few seconds.
            </p>

            {!state.scanComplete && !busy && (
                <button
                    onClick={startScan}
                    style={{ padding: "0.5rem 1rem", cursor: "pointer" }}
                >
                    {state.scanCancelled ? "Re-run scan" : "Start scan"}
                </button>
            )}

            {busy && (
                <div>
                    <div style={{ width: "100%", height: "0.5rem", backgroundColor: "#e0e0e0", borderRadius: "0.25rem", marginBottom: "0.5rem" }}>
                        <div
                            style={{
                                width: progress && progress.total > 0 ? `${Math.min(100, Math.round((progress.scanned / progress.total) * 100))}%` : "100%",
                                height: "100%",
                                backgroundColor: progress ? "#007bff" : "#adb5bd",
                                borderRadius: "0.25rem",
                            }}
                        />
                    </div>
                    <span>{progress ? `${progress.scanned} of ${progress.total} scanned` : "Scanning…"}</span>
                    <button onClick={cancelScan} style={{ marginLeft: "1rem", padding: "0.25rem 0.5rem", cursor: "pointer" }}>
                        Cancel
                    </button>
                </div>
            )}

            {state.scanError && (
                <p role="alert" style={{ color: "#dc3545", marginTop: "1rem" }}>
                    The scan did not run: {state.scanError}
                </p>
            )}

            {state.scanComplete && (
                <div style={{ marginTop: "1rem", padding: "1rem", backgroundColor: "#f8f9fa", borderRadius: "0.25rem" }}>
                    <p><strong>Agents found:</strong> {state.scanCounts.agents}</p>
                    <p><strong>Sensors active:</strong> {state.scanCounts.sensors}</p>
                    <p><strong>Gaps detected:</strong> {state.scanCounts.gaps}</p>
                </div>
            )}

            {state.scanCancelled && !busy && (
                <p style={{ color: "#856404", marginTop: "1rem" }}>
                    Scan cancelled. Coverage stays incomplete until a scan finishes; you can re-run
                    it now or with --full later.
                </p>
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
                channelError: "Telegram needs a chat id as well as the bot token",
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
            ? "Alert log path"
            : state.channelType === "telegram"
              ? "Bot token"
              : "Webhook URL";

    const channels: { type: ChannelType | null; label: string }[] = [
        { type: null, label: "Skip (no alerts)" },
        { type: "file", label: "File sink (local JSONL)" },
        { type: "slack", label: "Slack webhook" },
        { type: "telegram", label: "Telegram bot" },
        { type: "webhook", label: "Generic webhook" },
    ];

    return (
        <div>
            <h2 style={{ fontSize: "1.25rem", marginBottom: "1rem" }}>Alert channel (optional)</h2>
            <p style={{ marginBottom: "1rem" }}>
                Choose one alert sink. You can add more later in Settings.
                This step is skippable.
            </p>

            <div style={{ marginBottom: "1rem" }}>
                {channels.map(ch => (
                    <label key={ch.label} style={{ display: "block", marginBottom: "0.5rem", cursor: "pointer" }}>
                        <input
                            type="radio"
                            name="channel"
                            checked={state.channelType === ch.type}
                            onChange={() => selectChannel(ch.type)}
                            style={{ marginRight: "0.5rem" }}
                        />
                        {ch.label}
                    </label>
                ))}
            </div>

            {state.channelType !== null && (
                <div style={{ marginBottom: "1rem" }}>
                    <label style={{ display: "block", marginBottom: "0.5rem" }}>
                        {valueLabel}
                        <input
                            type="text"
                            value={state.channelValue}
                            onChange={event => update({ channelValue: event.target.value })}
                            disabled={testing}
                            style={{ display: "block", width: "100%", padding: "0.25rem", marginTop: "0.25rem" }}
                        />
                    </label>
                    {state.channelType === "telegram" && (
                        <label style={{ display: "block", marginBottom: "0.5rem" }}>
                            Chat id
                            <input
                                type="text"
                                value={state.channelChatId}
                                onChange={event => update({ channelChatId: event.target.value })}
                                disabled={testing}
                                style={{ display: "block", width: "100%", padding: "0.25rem", marginTop: "0.25rem" }}
                            />
                        </label>
                    )}
                    <button
                        onClick={sendTest}
                        disabled={testing}
                        style={{ padding: "0.5rem 1rem", cursor: testing ? "not-allowed" : "pointer" }}
                    >
                        {testing ? "Sending..." : "Send test alert"}
                    </button>
                    {state.channelTested && (
                        <span style={{ marginLeft: "1rem", color: "#28a745" }}>✓ Test sent</span>
                    )}
                </div>
            )}

            {state.channelError && (
                <p role="alert" style={{ color: "#dc3545" }}>
                    {state.channelError}
                </p>
            )}
        </div>
    );
}

// Step 4: Summary — only claims monitoring when a scan actually finished.
function Step4Summary({ state }: { state: WizardState }) {
    return (
        <div>
            <h2 style={{ fontSize: "1.25rem", marginBottom: "1rem" }}>Summary</h2>
            <div style={{ padding: "1rem", backgroundColor: "#f8f9fa", borderRadius: "0.25rem", marginBottom: "1rem" }}>
                <p><strong>Agents found:</strong> {state.scanComplete ? state.scanCounts.agents : "unknown (scan cancelled)"}</p>
                <p><strong>Sensors active:</strong> {state.scanComplete ? state.scanCounts.sensors : "unknown (scan cancelled)"}</p>
                <p><strong>Gaps detected:</strong> {state.scanComplete ? state.scanCounts.gaps : "unknown (scan cancelled)"}</p>
                <p><strong>Alert channel:</strong> {state.channelType || "None (skipped)"}</p>
                <p><strong>Channel tested:</strong> {state.channelTested ? "Yes" : "No"}</p>
            </div>
            <h3 style={{ fontSize: "1.1rem", marginBottom: "0.5rem" }}>Coverage limits</h3>
            <ul style={{ marginBottom: "1rem" }}>
                <li>Only agents started through Agenthound proxy are monitored</li>
                <li>Sensors require appropriate permissions (some may be degraded)</li>
                <li>Canary tokens detect exfiltration but not prevent it</li>
            </ul>
            {state.scanComplete ? (
                <p style={{ fontWeight: "bold", color: "#28a745" }}>
                    ✓ Monitoring now active
                </p>
            ) : (
                <p style={{ fontWeight: "bold", color: "#856404" }}>
                    Not monitoring yet — the scan did not finish, so coverage is incomplete.
                </p>
            )}
        </div>
    );
}
