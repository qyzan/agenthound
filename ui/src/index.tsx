// eslint-disable-next-line @typescript-eslint/no-unused-vars
import React from "react";
import ReactDOM from "react-dom/client";
import { HelpShortcut } from "./a11y/ShortcutSheet";
import { Wizard } from "./wizard/Wizard";

// eslint-disable-next-line @typescript-eslint/no-unused-vars
const SOCKET_PATH = "/home/eric/.local/share/agenthound/agenthound.sock";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
        <Wizard />
        <HelpShortcut />
    </React.StrictMode>
);