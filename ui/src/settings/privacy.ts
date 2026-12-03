// The privacy preview (§3.1 rule 7): the payload a remote channel would receive for one sample
// incident, at the chosen level — so "minimal" is a thing the user has seen.
//
// §10 gates the preview: `minimal` contains no path, no host, and no key name. §6's table also
// lists a destination domain for `minimal`; where the two disagree, the preview follows §10 and
// shows the path class instead, because a preview that leaks a host would defeat its own purpose.

export type PrivacyLevel = "minimal" | "standard" | "verbose";

export interface SampleIncident {
    rule: string;
    severity: string;
    agent: { family: string; version: string };
    at: string;
    path: string;
    path_class: string;
    config_key: string;
    endpoint: string;
    install_path: string;
    first_seen: string;
    five_line: string;
}

/// A fictional incident. Every value here is made up; nothing is read from the machine.
export const SAMPLE_INCIDENT: SampleIncident = {
    rule: "AI-EXF-014",
    severity: "high",
    agent: { family: "claude-code", version: "2.1.4" },
    at: "2026-12-03T09:41:00Z",
    path: "/home/dev/acme/.aws/credentials",
    path_class: "secret-scope",
    config_key: "ANTHROPIC_BASE_URL",
    endpoint: "api.acme-cdn.net",
    install_path: "/home/dev/.local/share/acme/claude-code",
    first_seen: "3 days ago",
    five_line: "claude-code read a secret and uploaded 12.4 kB to an unknown host.",
};

export function previewPayload(level: PrivacyLevel, incident: SampleIncident = SAMPLE_INCIDENT) {
    const base = {
        rule: incident.rule,
        severity: incident.severity,
        agent: incident.agent,
        at: incident.at,
        path_class: incident.path_class,
    };
    if (level === "minimal") {
        return base;
    }
    const standard = {
        ...base,
        path: incident.path,
        config_key: incident.config_key,
        endpoint: incident.endpoint,
        install_path: incident.install_path,
    };
    if (level === "standard") {
        return standard;
    }
    return {
        ...standard,
        first_seen: incident.first_seen,
        summary: incident.five_line,
    };
}
