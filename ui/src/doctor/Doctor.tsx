import React, { useEffect, useState } from "react";

import { Button, Pill, SeverityTag } from "../components/primitives";
import "../components/screen.css";
import { ipcDoctor, type DoctorBackend } from "./backend";
import {
    buildMatrix,
    describeRow,
    FIDELITY_EXIT,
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
    const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
    const toggle = (id: string, on: boolean) =>
        setOpen(prev => {
            const next = new Set(prev);
            if (on) next.add(id);
            else next.delete(id);
            return next;
        });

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

            {matrix.unknown.length > 0 && (
                <p role="note" className="ah-banner">
                    {t(matrix.unknown.length === 1 ? "doctor.unknown_one" : "doctor.unknown_many", {
                        count: matrix.unknown.length,
                        ids: matrix.unknown.map(state => state.id).join(", "),
                    })}
                </p>
            )}

            {/* T-286: one boxed list. Degraded states come first in a warning style; a row opens its
                detail in place (Enter/Space on the button, Escape closes). */}
            <ul className="ah-checks" aria-label={t("doctor.doctor")}>
                {report.degraded.map(state => (
                    <CheckRow
                        key={`degraded-${state.id}`}
                        rowId={`degraded-${state.id}`}
                        attr={{ "data-degraded": state.id }}
                        warn
                        open={open.has(`degraded-${state.id}`)}
                        onToggle={toggle}
                        lead={<SeverityTag tone="warn" label={t("doctor.degraded")} />}
                        title={state.title}
                        summary={state.detail}
                    >
                        <DetailTable
                            rows={[
                                [t("doctor.detail_status"), <SeverityTag tone="warn" label={t("doctor.degraded")} />],
                                [t("doctor.detail_what"), <span className="ah-check-text">{state.detail}</span>],
                                [t("doctor.detail_consequence"), state.consequence],
                                state.fix
                                    ? [
                                          t("doctor.detail_fix"),
                                          <Fix upgrade={state.fix} label={t("doctor.fix_label", { id: state.id })} />,
                                      ]
                                    : null,
                            ]}
                        />
                    </CheckRow>
                ))}
                {matrix.rows.map(row => (
                    <CheckRow
                        key={row.capability.id}
                        rowId={row.capability.id}
                        attr={{ "data-capability": row.capability.id }}
                        open={open.has(row.capability.id)}
                        onToggle={toggle}
                        lead={
                            <Pill tone={row.fidelity === "full" ? "ok" : row.fidelity === "none" ? "critical" : "warn"}>
                                <span data-state={row.fidelity} title={describeRow(row)}>
                                    {row.fidelity === "full"
                                        ? t("doctor.status_full")
                                        : row.fidelity === "none"
                                          ? t("doctor.status_unavailable")
                                          : t("doctor.status_limited")}
                                </span>
                            </Pill>
                        }
                        title={row.capability.capability}
                        summary={row.reason ?? row.capability.sees}
                    >
                        <DetailTable
                            rows={[
                                [t("doctor.detail_status"), <span className="ah-capability-meta">{describeRow(row)}</span>],
                                [t("doctor.detail_source"), `${row.capability.sensor} · ${row.capability.mechanism}`],
                                [t("doctor.sees"), row.capability.sees],
                                [t("doctor.cannot_see"), row.capability.misses],
                                row.reason ? [t("doctor.detail_why"), row.reason] : null,
                                row.fidelity !== "full" && row.capability.upgrade
                                    ? [
                                          t("doctor.detail_fix"),
                                          <Fix
                                              upgrade={row.capability.upgrade}
                                              label={t("doctor.fix_label", { id: row.capability.id })}
                                          />,
                                      ]
                                    : null,
                            ]}
                        />
                    </CheckRow>
                ))}
            </ul>
        </div>
    );
}

/** A check's detail as a two-column table: what each fact is, then the fact (T-289). */
function DetailTable({ rows }: { rows: Array<[string, React.ReactNode] | null> }) {
    return (
        <table className="ah-detail-table">
            <tbody>
                {rows
                    .filter((row): row is [string, React.ReactNode] => row !== null)
                    .map(([label, value]) => (
                        <tr key={label}>
                            <th scope="row">{label}</th>
                            <td>{value}</td>
                        </tr>
                    ))}
            </tbody>
        </table>
    );
}

interface CheckRowProps {
    rowId: string;
    attr: Record<string, string>;
    open: boolean;
    warn?: boolean;
    lead: React.ReactNode;
    title: string;
    summary: string;
    children: React.ReactNode;
    onToggle: (id: string, on: boolean) => void;
}

/** One line of the boxed list: a button that opens its own detail underneath. */
function CheckRow({ rowId, attr, open, warn, lead, title, summary, children, onToggle }: CheckRowProps) {
    const button = React.useRef<HTMLButtonElement>(null);
    return (
        <li
            {...attr}
            className="ah-check"
            data-warn={warn ? "true" : undefined}
            onKeyDown={event => {
                if (event.key === "Escape" && open) {
                    event.stopPropagation();
                    onToggle(rowId, false);
                    button.current?.focus();
                }
            }}
        >
            <button
                type="button"
                ref={button}
                className="ah-check-row"
                aria-expanded={open}
                aria-controls={`check-${rowId}`}
                onClick={() => onToggle(rowId, !open)}
            >
                <span className="ah-check-main">
                    <strong className="ah-check-title">{title}</strong>
                    <span className="ah-check-summary">{summary}</span>
                </span>
                <span className="ah-check-lead">{lead}</span>
                <span className="ah-check-chevron" aria-hidden="true" data-open={open}>
                    ›
                </span>
            </button>
            {open && (
                <div id={`check-${rowId}`} className="ah-check-detail">
                    {children}
                </div>
            )}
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
                <Button variant="quiet" aria-label={t("doctor.copy_label", { label })} onClick={copy}>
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
