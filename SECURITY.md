# Security policy

agenthound watches other processes, so a bug in it matters more than in most tools: it
can hide an incident or invent one. Reports are welcome from anyone.

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x (pre-release) | yes |
| older | no — upgrade first |

## Reporting a vulnerability

**Do not open a public issue or pull request for a vulnerability.** Use the repository's
**Security** tab → **Report a vulnerability** (GitHub private vulnerability reporting);
that opens a private advisory only the maintainers can see. If private reporting is not
available on this repository, open an issue that says only that you have a security
report and wait for a maintainer to contact you — no details there.

Please include:

- the version (`agenthound --version`) and how it was installed;
- the OS, and whether high-fidelity sensors were enabled;
- what went wrong (missed alert, false alert, crash, privilege problem) and the shortest
  steps that reproduce it;
- the smallest event, rule or config excerpt that shows it.

## What never to send

Evidence is metadata and keyed digests by design, but bundles still name paths and hosts.
Redact real hostnames, usernames and paths before attaching anything, and never paste API
keys, OAuth tokens or `.env` contents — not even ones that look fake.

## Scope

In scope: the sensors and the event pipeline, the detection engine and the shipped rules,
the alert sinks, the daemon IPC surface, the desktop shell, and the release artifacts.

Out of scope: findings the monitor correctly reports about your own agents; the agents
and vendors it watches (report those upstream); and anything that needs a machine that is
already compromised or root access.

## What to expect

This is a pre-release project, so reports are acknowledged as fast as the maintainers can
manage, and a fix ships in the next release with credit unless you ask otherwise.
