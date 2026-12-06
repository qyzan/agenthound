import React, { useEffect, useState } from "react";

import { Button, Pill, SeverityTag } from "../components/primitives";
import "../components/screen.css";
import { ipcDoctor, type DoctorBackend } from "./backend";
import {
    buildMatrix,
    describeRow,
    FIDELITY_EXIT,
    type DegradedState,
    type DoctorReport,
    type Upgrade,
} from "./capabilities";
import "./doctor.css";
import { t } from "../i18n/en";

// The Doctor (`docs/desktop.md` §2.5, §8): the capability matrix for this machine — what each
// sensor sees, what it cannot, why — with one copy-paste fix per gap, and the degraded states in
// effect. The exit code is the CLI's; this screen says the same thing in words (T-283).

export interface DoctorProps {
    backend?: DoctorBackend;
    /** Bumped by every event batch: the screen re-reads in place (T-176). */
    revision?: number;
}

export function Doctor({ backend = ipcDoctor, revision = 0 }: DoctorProps) {
    const [report, setReport] = useState<DoctorReport | null>(null);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        backend
            .report()
            .then(setReport)
            .catch(problem => setError(String(problem)));
    }, [backend, revision]);

    if (error) {
        return (
            <div className="ah-screen ah-doctor">
                <h1 className="ah-screen-title">{t("doctor.doctor")}</h1>
                <p role="alert" className="ah-banner">
                    {t("doctor.doctor_unavailable")}{error}
                </p>
                <p className="ah-muted">{t("doctor.coverage_is_unknown_right_now_nothing_is_shown_as_healthy_on_a_guess")}</p>
            </div>
        );
    }

    if (!report) {
        return (
            <div className="ah-screen ah-doctor">
                <h1 className="ah-screen-title">{t("doctor.doctor")}</h1>
                <p className="ah-muted">{t("doctor.reading_this_machines_capabilities")}</p>
            </div>
        );
    }

    const matrix = buildMatrix(report);
    const degradedCount = report.degraded.length;
    const fullCount = matrix.rows.filter(row => FIDELITY_EXIT[row.fidelity] === 0).length;
    const limitations =
        degradedCount === 0
            ? t("doctor.no_limitations")
            : degradedCount === 1
              ? t("doctor.limitation_one")
              : t("doctor.limitation_many", { count: degradedCount });

    return (
        <div className="ah-screen ah-doctor">
            <h1 className="ah-screen-title">{t("doctor.doctor")}</h1>
            <p className="ah-doctor-summary" aria-label={t("doctor.doctor_summary")}>
                {t("doctor.summary_checks", { full: fullCount, total: matrix.rows.length })} · {limitations}
            </p>

            <ul className="ah-capabilities">
                {matrix.rows.map(row => (
                    <li
                        key={row.capability.id}
                        data-capability={row.capability.id}
                        className="ah-capability"
                    >
                        <div className="ah-capability-head">
                            <strong>{row.capability.capability}</strong>
                            <Pill tone={row.fidelity === "full" ? "ok" : row.fidelity === "none" ? "critical" : "warn"}>
                                <span data-state={row.fidelity}>{describeRow(row)}</span>
                            </Pill>
                        </div>
                        <div className="ah-capability-meta">
                            {row.capability.sensor} · {row.capability.mechanism}
                        </div>
                        <dl className="ah-capability-sees">
                            <div>
                                <dt>{t("doctor.sees")}</dt>
                                <dd>{row.capability.sees}</dd>
                            </div>
                            <div>
                                <dt>{t("doctor.cannot_see")}</dt>
                                <dd>{row.capability.misses}</dd>
                            </div>
                        </dl>
                        {row.reason && <div className="ah-muted">{row.reason}</div>}
                        {row.fidelity !== "full" && row.capability.upgrade && (
                            <Fix upgrade={row.capability.upgrade} label={`fix ${row.capability.id}`} />
                        )}
                    </li>
                ))}
            </ul>

            {matrix.unknown.length > 0 && (
                <p role="note" className="ah-banner">
                    {t(matrix.unknown.length === 1 ? "doctor.unknown_one" : "doctor.unknown_many", {
                        count: matrix.unknown.length,
                        ids: matrix.unknown.map(state => state.id).join(", "),
                    })}
                </p>
            )}

            <section aria-label={t("doctor.degraded_states")} className="ah-degraded">
                <h2 className="ah-section-title">{t("doctor.degraded_states")}</h2>
                {degradedCount === 0 ? (
                    <p className="ah-muted">{t("doctor.none_reported")}</p>
                ) : (
                    <ul className="ah-degraded-list">
                        {report.degraded.map(state => (
                            <DegradedItem key={state.id} state={state} />
                        ))}
                    </ul>
                )}
            </section>
        </div>
    );
}

function DegradedItem({ state }: { state: DegradedState }) {
    return (
        <li data-degraded={state.id} className="ah-degraded-item">
            <div>
                <SeverityTag tone="warn" label="Degraded" /> <strong>{state.title}</strong> — {state.detail}
            </div>
            <div className="ah-muted">{state.consequence}</div>
            {state.fix && <Fix upgrade={state.fix} label={`fix ${state.id}`} />}
        </li>
    );
}

function Fix({ upgrade, label }: { upgrade: Upgrade; label: string }) {
    const [copied, setCopied] = useState(false);
    const [failed, setFailed] = useState(false);

    const copy = async () => {
        try {
            await navigator.clipboard.writeText(upgrade.value);
            setCopied(true);
            setFailed(false);
        } catch {
            setFailed(true);
        }
    };

    return (
        <div className="ah-doctor-fix">
            <div className="ah-fix-command">
                <code data-fix>{upgrade.value}</code>
                <Button variant="quiet" aria-label={`copy ${label}`} onClick={copy}>
                    {t("doctor.copy")}</Button>
                {copied && (
                    <span role="status" className="ah-fix-status">
                        {" "}
                        {t("doctor.copied")}</span>
                )}
                {failed && <span className="ah-fix-failed"> {t("doctor.copy_failed")}</span>}
            </div>
            <div className="ah-muted">
                {upgrade.kind === "command" ? t("doctor.command") : t("doctor.setting")} · {upgrade.why}
                {upgrade.needs_root && t("doctor.needs_root_and_stays_off_until_you_run_it")}
            </div>
        </div>
    );
}
