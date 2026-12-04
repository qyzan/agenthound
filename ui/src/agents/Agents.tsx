// `docs/desktop.md` §2.2: inventory grouped by family with version, channel, config directory and
// the shadow flag. Read-only — nothing here uninstalls or kills an agent.

import React, { useEffect, useState } from "react";

import { ipcAgents, type AgentRow, type AgentsBackend } from "./backend";

export interface AgentsProps {
    backend?: AgentsBackend;
}

export function Agents({ backend = ipcAgents }: AgentsProps) {
    const [rows, setRows] = useState<AgentRow[] | null>(null);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        backend
            .list()
            .then(setRows)
            .catch(problem => setError(String(problem)));
    }, [backend]);

    if (error) {
        return (
            <div style={page}>
                <h1 style={title}>Agents</h1>
                <p role="alert" style={{ color: "#dc3545" }}>
                    Agent inventory unavailable: {error}
                </p>
                <p style={{ color: "#666" }}>No rows are shown rather than an empty machine.</p>
            </div>
        );
    }

    if (!rows) {
        return (
            <div style={page}>
                <h1 style={title}>Agents</h1>
                <p>Reading the inventory…</p>
            </div>
        );
    }

    if (rows.length === 0) {
        return (
            <div style={page}>
                <h1 style={title}>Agents</h1>
                <p style={{ color: "#666" }}>No agent found on this machine.</p>
            </div>
        );
    }

    const families = [...new Set(rows.map(row => row.family))].sort();

    return (
        <div style={page}>
            <h1 style={title}>Agents</h1>
            <p style={summary}>
                {rows.length} install(s) across {families.length} family(ies)
            </p>
            {families.map(family => (
                <section key={family} aria-label={family} style={{ marginBottom: "1.5rem" }}>
                    <h2 style={familyTitle}>{family}</h2>
                    <table style={{ width: "100%", borderCollapse: "collapse", fontSize: "0.85rem" }}>
                        <thead>
                            <tr>
                                <th style={th}>Path</th>
                                <th style={th}>Version</th>
                                <th style={th}>Channel</th>
                                <th style={th}>Shadow</th>
                            </tr>
                        </thead>
                        <tbody>
                            {rows
                                .filter(row => row.family === family)
                                .map(row => (
                                    <tr key={`${row.family}-${row.path}`} data-agent-path={row.path}>
                                        <td style={td}>
                                            <code>{row.path}</code>
                                        </td>
                                        <td style={td}>{row.version ?? "-"}</td>
                                        <td style={td}>{row.channel ?? "-"}</td>
                                        <td style={td}>{row.shadow ? "yes" : "no"}</td>
                                    </tr>
                                ))}
                        </tbody>
                    </table>
                </section>
            ))}
        </div>
    );
}

const page: React.CSSProperties = { padding: "2rem", fontFamily: "system-ui", maxWidth: "1080px", margin: "0 auto" };
const title: React.CSSProperties = { fontSize: "1.5rem", marginBottom: "0.75rem" };
const summary: React.CSSProperties = { fontSize: "0.85rem", color: "#444", marginBottom: "1.25rem" };
const familyTitle: React.CSSProperties = { fontSize: "1.05rem", marginBottom: "0.35rem" };
const th: React.CSSProperties = { textAlign: "left", borderBottom: "1px solid #dee2e6", padding: "0.35rem" };
const td: React.CSSProperties = { borderBottom: "1px solid #f1f3f5", padding: "0.35rem" };
