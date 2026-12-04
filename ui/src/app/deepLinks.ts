// The `agenthound://deep-link` event from the shell (`ui/src/main.rs`). In a plain browser there
// is no shell to listen to, so subscribing is a no-op that still returns an unsubscribe function.

import { listen } from "@tauri-apps/api/event";

import { inShell } from "../ipc_client";

export function subscribeDeepLinks(handler: (url: string) => void): () => void {
    if (!inShell()) return () => {};
    const pending = listen<string>("agenthound://deep-link", event => handler(event.payload));
    return () => {
        pending.then(unlisten => unlisten()).catch(() => {});
    };
}
