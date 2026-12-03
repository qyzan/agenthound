// `agenthound://` links replace HTTP callbacks (`docs/desktop.md` §4, ADR-0006 decision 7): a chat
// message can link an incident, and following it opens that incident. Nothing else is reachable.

export type DeepLink =
    | { kind: "incident"; id: string }
    | { kind: "timeline" }
    | { kind: "settings" };

export type DeepLinkResult = { ok: true; link: DeepLink } | { ok: false; reason: string };

const INCIDENT_ID = /^inc_[a-z0-9]{1,32}$/;

export function parseDeepLink(url: string): DeepLinkResult {
    let parsed: URL;
    try {
        parsed = new URL(url);
    } catch {
        return { ok: false, reason: `not a URL: ${url}` };
    }
    if (parsed.protocol !== "agenthound:") {
        return { ok: false, reason: `not an agenthound:// link: ${parsed.protocol}` };
    }
    // A non-special scheme has no notion of a path-only URL: `agenthound://incident/inc_9f2a` puts
    // `incident` in `host`, so the route is host + pathname.
    const path = `${parsed.host}${parsed.pathname}`.replace(/^\/+/, "").replace(/\/+$/, "");
    if (path === "timeline") return { ok: true, link: { kind: "timeline" } };
    if (path === "settings") return { ok: true, link: { kind: "settings" } };
    if (path.startsWith("incident/")) {
        const id = path.slice("incident/".length);
        if (INCIDENT_ID.test(id)) return { ok: true, link: { kind: "incident", id } };
        return { ok: false, reason: `not an incident id: ${id}` };
    }
    return { ok: false, reason: `unknown deep link path: ${path || "(none)"}` };
}
