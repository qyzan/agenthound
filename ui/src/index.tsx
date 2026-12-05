import React from "react";
import ReactDOM from "react-dom/client";
import { HelpShortcut } from "./a11y/ShortcutSheet";
import { App } from "./app/App";
import "./theme/theme.css";

// The window's root (T-144). `App` owns the nav and the §8 notice; the screens below it are the
// ones the cards built, and each one states its own degraded case.
ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
        <App />
        <HelpShortcut />
    </React.StrictMode>
);
