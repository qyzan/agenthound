import React, { useState } from "react";

export type WizardStep = 1 | 2 | 3 | 4;

export interface WizardState {
    step: WizardStep;
    consentGiven: boolean;
    scanComplete: boolean;
    scanCounts: { agents: number; sensors: number; gaps: number };
    scanCancelled: boolean;
    channelConfigured: boolean;
    channelType: "file" | "slack" | "telegram" | "webhook" | null;
    channelTested: boolean;
    monitoringStarted: boolean;
}

export interface WizardProps {
    onComplete?: (state: WizardState) => void;
}

export function Wizard({ onComplete }: WizardProps) {
    const [state, setState] = useState<WizardState>({
        step: 1,
        consentGiven: false,
        scanComplete: false,
        scanCounts: { agents: 0, sensors: 0, gaps: 0 },
        scanCancelled: false,
        channelConfigured: false,
        channelType: null,
        channelTested: false,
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

    const canProceed = () => {
        switch (state.step) {
            case 1: return state.consentGiven;
            case 2: return state.scanComplete || state.scanCancelled;
            case 3: return true; // skippable
            case 4: return true;
            default: return false;
        }
    };

    return (
        <div style={{ padding: "2rem", fontFamily: "system-ui", maxWidth: "640px", margin: "0 auto" }}>
            <h1 style={{ fontSize: "1.5rem", marginBottom: "1.5rem" }}>First-run wizard</h1>

            <nav style={{ marginBottom: "2rem" }}>
                {([1, 2, 3, 4] as WizardStep[]).map(s => (
                    <span
                        key={s}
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
                {state.step === 2 && <Step2Scan state={state} update={update} />}
                {state.step === 3 && <Step3Channel state={state} update={update} />}
                {state.step === 4 && <Step4Summary state={state} update={update} />}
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

// Step 2: Scan
function Step2Scan({ state, update }: { state: WizardState; update: (p: Partial<WizardState>) => void }) {
    const [scanning, setScanning] = React.useState(false);
    const [progress, setProgress] = React.useState(0);

    const startScan = () => {
        setScanning(true);
        setProgress(0);
        // Simulate scan progress (in production, this would call scan.start IPC)
        const interval = setInterval(() => {
            setProgress(p => {
                if (p >= 100) {
                    clearInterval(interval);
                    setScanning(false);
                    update({
                        scanComplete: true,
                        scanCounts: { agents: 3, sensors: 7, gaps: 1 },
                    });
                    return 100;
                }
                return p + 10;
            });
        }, 200);
    };

    const cancelScan = () => {
        setScanning(false);
        update({ scanCancelled: true });
    };

    return (
        <div>
            <h2 style={{ fontSize: "1.25rem", marginBottom: "1rem" }}>Initial scan</h2>
            <p style={{ marginBottom: "1rem" }}>
                Agenthound will scan your machine for installed AI agents, sensors, and
                configuration. This takes a few seconds.
            </p>

            {!state.scanComplete && !state.scanCancelled && (
                <>
                    {!scanning ? (
                        <button onClick={startScan} style={{ padding: "0.5rem 1rem", cursor: "pointer" }}>
                            Start scan
                        </button>
                    ) : (
                        <div>
                            <div style={{ width: "100%", height: "0.5rem", backgroundColor: "#e0e0e0", borderRadius: "0.25rem", marginBottom: "0.5rem" }}>
                                <div style={{ width: `${progress}%`, height: "100%", backgroundColor: "#007bff", borderRadius: "0.25rem" }} />
                            </div>
                            <span>{progress}%</span>
                            <button onClick={cancelScan} style={{ marginLeft: "1rem", padding: "0.25rem 0.5rem", cursor: "pointer" }}>
                                Cancel
                            </button>
                        </div>
                    )}
                </>
            )}

            {state.scanComplete && (
                <div style={{ marginTop: "1rem", padding: "1rem", backgroundColor: "#f8f9fa", borderRadius: "0.25rem" }}>
                    <p><strong>Agents found:</strong> {state.scanCounts.agents}</p>
                    <p><strong>Sensors active:</strong> {state.scanCounts.sensors}</p>
                    <p><strong>Gaps detected:</strong> {state.scanCounts.gaps}</p>
                </div>
            )}

            {state.scanCancelled && (
                <p style={{ color: "#dc3545" }}>Scan cancelled. You can re-run with --full later.</p>
            )}
        </div>
    );
}

// Step 3: Alert channel (skippable)
function Step3Channel({ state, update }: { state: WizardState; update: (p: Partial<WizardState>) => void }) {
    const [testing, setTesting] = React.useState(false);

    const selectChannel = (type: WizardState["channelType"]) => {
        update({ channelType: type, channelConfigured: type !== null });
    };

    const sendTest = () => {
        setTesting(true);
        setTimeout(() => {
            setTesting(false);
            update({ channelTested: true });
        }, 1000);
    };

    const channels: { type: WizardState["channelType"]; label: string }[] = [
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
        </div>
    );
}

// Step 4: Summary
function Step4Summary({ state, update }: { state: WizardState; update: (p: Partial<WizardState>) => void }) {
    React.useEffect(() => {
        update({ monitoringStarted: true });
    }, []);

    return (
        <div>
            <h2 style={{ fontSize: "1.25rem", marginBottom: "1rem" }}>Summary</h2>
            <div style={{ padding: "1rem", backgroundColor: "#f8f9fa", borderRadius: "0.25rem", marginBottom: "1rem" }}>
                <p><strong>Agents found:</strong> {state.scanCounts.agents}</p>
                <p><strong>Sensors active:</strong> {state.scanCounts.sensors}</p>
                <p><strong>Gaps detected:</strong> {state.scanCounts.gaps}</p>
                <p><strong>Alert channel:</strong> {state.channelType || "None (skipped)"}</p>
                <p><strong>Channel tested:</strong> {state.channelTested ? "Yes" : "No"}</p>
            </div>
            <h3 style={{ fontSize: "1.1rem", marginBottom: "0.5rem" }}>Coverage limits</h3>
            <ul style={{ marginBottom: "1rem" }}>
                <li>Only agents started through Agenthound proxy are monitored</li>
                <li>Sensors require appropriate permissions (some may be degraded)</li>
                <li>Canary tokens detect exfiltration but not prevent it</li>
            </ul>
            <p style={{ fontWeight: "bold", color: "#28a745" }}>
                ✓ Monitoring now active
            </p>
        </div>
    );
}