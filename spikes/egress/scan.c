// S1 spike: unprivileged socket -> pid -> lineage attribution cost and coverage.
// Throwaway measurement code. Usage:
//   scan --interval-ms 2000 --mode full|tree --root PID [--duration-ms N] --out FILE
// Prints one match per line: "<monotonic_ns> <pid> <inode> <remote>" and a
// "key=value" summary on stderr.
#define _GNU_SOURCE
#include <dirent.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define MAXSOCK 8192
#define MAXPID 16384

struct ent { unsigned long inode; int used; };
static struct ent tab[MAXSOCK];

static void tab_clear(void) { memset(tab, 0, sizeof tab); }

static unsigned h(unsigned long k) { return (unsigned)((k * 2654435761u) % MAXSOCK); }

static int tab_put(unsigned long inode) {
    unsigned i = h(inode);
    for (int n = 0; n < 64; n++) {
        unsigned j = (i + n) % MAXSOCK;
        if (!tab[j].used) { tab[j].used = 1; tab[j].inode = inode; return 0; }
        if (tab[j].inode == inode) return 1;
    }
    return -1;
}

static int tab_has(unsigned long inode) {
    unsigned i = h(inode);
    for (int n = 0; n < 64; n++) {
        unsigned j = (i + n) % MAXSOCK;
        if (!tab[j].used) return 0;
        if (tab[j].inode == inode) return 1;
    }
    return 0;
}

static long long now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long long)ts.tv_sec * 1000000000LL + ts.tv_nsec;
}

static double cpu_s(void) {
    struct timespec ts;
    clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}

static long ctxt(const char *key) {
    FILE *f = fopen("/proc/self/status", "r");
    if (!f) return -1;
    char line[256];
    long v = -1;
    size_t klen = strlen(key);
    while (fgets(line, sizeof line, f))
        if (!strncmp(line, key, klen)) v = atol(line + klen);
    fclose(f);
    return v;
}

// Returns number of ESTABLISHED sockets loaded into tab; fills counters.
static int load_established(int *closed_wait, int *time_wait) {
    const char *files[] = {"/proc/net/tcp", "/proc/net/tcp6"};
    int established = 0;
    tab_clear();
    for (int k = 0; k < 2; k++) {
        FILE *f = fopen(files[k], "r");
        if (!f) continue;
        char line[512];
        if (!fgets(line, sizeof line, f)) { fclose(f); continue; } // header
        while (fgets(line, sizeof line, f)) {
            char *tok[16];
            int n = 0;
            char *save = NULL;
            for (char *t = strtok_r(line, " \t\n", &save); t && n < 16;
                 t = strtok_r(NULL, " \t\n", &save))
                tok[n++] = t;
            if (n < 10) continue;
            int st = (int)strtol(tok[3], NULL, 16);
            unsigned long inode = strtoul(tok[9], NULL, 10);
            if (st == 0x01) { if (tab_put(inode) == 0) established++; }
            else if (st == 0x08) (*closed_wait)++;
            else if (st == 0x06) (*time_wait)++;
        }
        fclose(f);
    }
    return established;
}

struct pidlist { pid_t pid[MAXPID]; pid_t ppid[MAXPID]; int n; };

static int read_ppid(pid_t pid) {
    char path[64], buf[1024];
    snprintf(path, sizeof path, "/proc/%d/stat", (int)pid);
    int fd = open(path, O_RDONLY);
    if (fd < 0) return -1;
    ssize_t r = read(fd, buf, sizeof buf - 1);
    close(fd);
    if (r <= 0) return -1;
    buf[r] = 0;
    char *p = strrchr(buf, ')');
    if (!p) return -1;
    int ppid = -1;
    if (sscanf(p + 2, "%*c %d", &ppid) != 1) return -1;
    return ppid;
}

static void load_pids(struct pidlist *pl) {
    pl->n = 0;
    DIR *d = opendir("/proc");
    if (!d) return;
    struct dirent *e;
    while ((e = readdir(d)) && pl->n < MAXPID) {
        if (e->d_name[0] < '0' || e->d_name[0] > '9') continue;
        pid_t pid = (pid_t)atoi(e->d_name);
        int pp = read_ppid(pid);
        if (pp < 0) continue;
        pl->pid[pl->n] = pid;
        pl->ppid[pl->n] = pp;
        pl->n++;
    }
    closedir(d);
}

static int in_tree(const struct pidlist *pl, pid_t root, pid_t pid) {
    // walk up at most 64 levels
    for (int depth = 0; depth < 64 && pid > 0; depth++) {
        if (pid == root) return 1;
        int found = 0;
        for (int i = 0; i < pl->n; i++)
            if (pl->pid[i] == pid) { pid = pl->ppid[i]; found = 1; break; }
        if (!found) return 0;
    }
    return 0;
}

static volatile sig_atomic_t stop = 0;
static void on_term(int s) { (void)s; stop = 1; }

int main(int argc, char **argv) {
    long interval_ms = 2000;
    long duration_ms = 20000;
    long tree_refresh = 1; // ticks between full /proc ppid walks in tree mode
    const char *mode = "full";
    pid_t root = 0;
    const char *out = "/dev/stdout";
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--interval-ms") && i + 1 < argc) interval_ms = atol(argv[++i]);
        else if (!strcmp(argv[i], "--duration-ms") && i + 1 < argc) duration_ms = atol(argv[++i]);
        else if (!strcmp(argv[i], "--mode") && i + 1 < argc) mode = argv[++i];
        else if (!strcmp(argv[i], "--root") && i + 1 < argc) root = (pid_t)atoi(argv[++i]);
        else if (!strcmp(argv[i], "--tree-refresh") && i + 1 < argc) tree_refresh = atol(argv[++i]);
        else if (!strcmp(argv[i], "--out") && i + 1 < argc) out = argv[++i];
    }
    FILE *o = strcmp(out, "/dev/stdout") ? fopen(out, "w") : stdout;
    if (!o) { perror("out"); return 2; }
    setvbuf(o, NULL, _IOLBF, 0);

    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sa.sa_handler = on_term;
    sigaction(SIGTERM, &sa, NULL);
    sigaction(SIGINT, &sa, NULL);

    long ctxt_before = ctxt("voluntary_ctxt_switches:");
    long ctxtn_before = ctxt("nonvoluntary_ctxt_switches:");
    double cpu0 = cpu_s();
    long long t_start = now_ns();
    long long t_end = t_start + duration_ms * 1000000LL;

    long ticks = 0, matches = 0;
    double tick_sum = 0, tick_max = 0;
    long pids_scanned = 0, established_sum = 0, time_wait_sum = 0, closed_wait_sum = 0;

    while (!stop) {
        long long t0 = now_ns();
        int cw = 0, tw = 0;
        int established = load_established(&cw, &tw);
        established_sum += established;
        time_wait_sum += tw;
        closed_wait_sum += cw;

        static struct pidlist pl;
        int use_tree = !strcmp(mode, "tree") && root > 0;
        if (use_tree && (ticks == 0 || tree_refresh <= 1 || ticks % tree_refresh == 0))
            load_pids(&pl);
        DIR *proc = opendir("/proc");
        if (proc) {
            struct dirent *e;
            while ((e = readdir(proc))) {
                if (e->d_name[0] < '0' || e->d_name[0] > '9') continue;
                pid_t pid = (pid_t)atoi(e->d_name);
                if (use_tree && !in_tree(&pl, root, pid)) continue;
                char fdd[64];
                snprintf(fdd, sizeof fdd, "/proc/%d/fd", (int)pid);
                DIR *fd = opendir(fdd);
                if (!fd) continue;
                pids_scanned++;
                struct dirent *fe;
                while ((fe = readdir(fd))) {
                    if (fe->d_name[0] == '.') continue;
                    char p[80], lnk[128];
                    snprintf(p, sizeof p, "%s/%s", fdd, fe->d_name);
                    ssize_t r = readlink(p, lnk, sizeof lnk - 1);
                    if (r <= 0) continue;
                    lnk[r] = 0;
                    if (strncmp(lnk, "socket:[", 8)) continue;
                    unsigned long inode = strtoul(lnk + 8, NULL, 10);
                    if (tab_has(inode)) {
                        fprintf(o, "%lld %d %lu %s\n", now_ns(), (int)pid, inode, mode);
                        matches++;
                    }
                }
                closedir(fd);
            }
            closedir(proc);
        }
        long long t1 = now_ns();
        double us = (double)(t1 - t0) / 1000.0;
        tick_sum += us;
        if (us > tick_max) tick_max = us;
        ticks++;
        long long next = t0 + interval_ms * 1000000LL;
        long long now = now_ns();
        if (next > now) {
            struct timespec req = {(time_t)((next - now) / 1000000000LL),
                                   (long)((next - now) % 1000000000LL)};
            nanosleep(&req, NULL);
        }
        if (now_ns() >= t_end) break;
    }

    double cpu1 = cpu_s();
    long long t_stop = now_ns();
    double wall = (double)(t_stop - t_start) / 1e9;
    long ctxt_after = ctxt("voluntary_ctxt_switches:");
    long ctxtn_after = ctxt("nonvoluntary_ctxt_switches:");
    fprintf(stderr, "mode=%s interval_ms=%ld tree_refresh=%ld wall_s=%.3f ticks=%ld\n",
            mode, interval_ms, tree_refresh, wall, ticks);
    fprintf(stderr, "cpu_ms=%.1f cpu_pct=%.3f\n", (cpu1 - cpu0) * 1000.0,
            wall > 0 ? (cpu1 - cpu0) / wall * 100.0 : 0);
    fprintf(stderr, "tick_avg_us=%.1f tick_max_us=%.1f\n",
            ticks ? tick_sum / ticks : 0, tick_max);
    fprintf(stderr, "pids_per_tick=%.1f established_per_tick=%.1f time_wait_per_tick=%.1f\n",
            ticks ? (double)pids_scanned / ticks : 0,
            ticks ? (double)established_sum / ticks : 0,
            ticks ? (double)time_wait_sum / ticks : 0);
    fprintf(stderr, "ctxt_voluntary_per_s=%.2f ctxt_involuntary_per_s=%.2f matches=%ld\n",
            wall > 0 ? (double)(ctxt_after - ctxt_before) / wall : 0,
            wall > 0 ? (double)(ctxtn_after - ctxtn_before) / wall : 0, matches);
    if (o != stdout) fclose(o);
    return 0;
}
