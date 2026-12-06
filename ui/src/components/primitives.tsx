// The shell's shared vocabulary (`docs/design.md`): `Button`, `Card`, `Pill` and `SeverityTag`.
// Every colour comes from `--ah-*` in `primitives.css`, which reads `ui/src/theme/tokens.ts`
// through `theme.css` — a component here never holds a hex.

import React from "react";

import "./primitives.css";
import "./forms.css";

export type ButtonVariant = "primary" | "secondary" | "quiet" | "tab";

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
    variant?: ButtonVariant;
}

export function Button({ variant = "secondary", className, type = "button", ...rest }: ButtonProps) {
    return (
        <button
            type={type}
            className={`ah-button ah-button-${variant}${className ? ` ${className}` : ""}`}
            {...rest}
        />
    );
}

export interface CardProps {
    /** A heading for the card; omitted when the caller already heads the region. */
    title?: React.ReactNode;
    children: React.ReactNode;
    /** Rendered as this element so callers keep their own landmarks and names. */
    as?: "section" | "div" | "aside" | "form";
    labelledBy?: string;
    className?: string;
}

export function Card({ title, children, as: Tag = "section", labelledBy, className }: CardProps) {
    return (
        <Tag
            className={`ah-card${className ? ` ${className}` : ""}`}
            aria-labelledby={labelledBy}
        >
            {title !== undefined && <h2 className="ah-card-title">{title}</h2>}
            {children}
        </Tag>
    );
}

/** The four severity tones, plus `neutral` for everything that is not a severity. */
export type Tone = "warn" | "critical" | "high" | "ok" | "neutral";

export interface PillProps {
    tone?: Tone;
    children: React.ReactNode;
    className?: string;
}

export function Pill({ tone = "neutral", children, className }: PillProps) {
    return <span className={`ah-pill ah-pill-${tone}${className ? ` ${className}` : ""}`}>{children}</span>;
}

/** The severity icon: a shape per tier, so the colour is never the only signal (§6). */
const SEVERITY_ICON: Record<Tone, string> = {
    critical: "M12 2l10 10-10 10L2 12z",
    // Warn and high are different severities, so they are different outlines too: a bare triangle
    // against one carrying the exclamation. Colour repeats the word; it never carries it (§6).
    warn: "M12 3l9 16H3z",
    high: "M12 3l9 16H3z M12 10v4 M12 17.5v.5",
    ok: "M4 12l5 5L20 6",
    neutral: "M12 4a8 8 0 1 0 0 16a8 8 0 0 0 0-16z",
};

export interface SeverityTagProps {
    tone: Tone;
    /** The word: *Critical*, *High*, *Resolved* — the colour repeats it, never replaces it. */
    label: string;
}

export function SeverityTag({ tone, label }: SeverityTagProps) {
    return (
        <Pill tone={tone}>
            <svg className="ah-severity-icon" width="12" height="12" viewBox="0 0 24 24" aria-hidden="true">
                <path
                    d={SEVERITY_ICON[tone]}
                    fill={tone === "critical" ? "currentColor" : "none"}
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                />
            </svg>
            {label}
        </Pill>
    );
}
