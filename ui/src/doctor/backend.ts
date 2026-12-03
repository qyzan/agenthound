// The Doctor reads one report from the daemon: what each sensor actually reached on this machine,
// plus the degraded states in effect (`docs/desktop.md` §2.5, §8). The app adds the static matrix
// and the fixes; it never decides a capability on its own.

import { daemonRequest } from "../ipc_client";
import type { DoctorReport } from "./capabilities";

export interface DoctorBackend {
    report(): Promise<DoctorReport>;
}

export const ipcDoctor: DoctorBackend = {
    async report() {
        return await daemonRequest<DoctorReport>("doctor.report");
    },
};
