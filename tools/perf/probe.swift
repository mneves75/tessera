// One measured launch of Tessera: spawns the binary, waits for its first on-screen window, waits
// until it goes idle, samples an idle window, prints one JSON object and terminates the process.
// Usage: probe <binary> <data-dir> <idle-seconds> [files…]
import CoreGraphics
import Darwin
import Foundation

let args = CommandLine.arguments
guard args.count >= 4, let idleSeconds = Double(args[3]) else {
    FileHandle.standardError.write("usage: probe <binary> <data-dir> <idle-seconds> [files…]\n".data(using: .utf8)!)
    exit(2)
}

var timebase = mach_timebase_info_data_t()
mach_timebase_info(&timebase)
func ticksToMs(_ t: UInt64) -> Double { Double(t) * Double(timebase.numer) / Double(timebase.denom) / 1e6 }
func nowMs() -> Double { ticksToMs(mach_absolute_time()) }

func usage(_ pid: pid_t) -> rusage_info_v4? {
    var info = rusage_info_v4()
    let rc = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
    }
    return rc == 0 ? info : nil
}
func cpuMs(_ u: rusage_info_v4) -> Double { ticksToMs(u.ri_user_time + u.ri_system_time) }
func wakeups(_ u: rusage_info_v4) -> UInt64 { u.ri_interrupt_wkups + u.ri_pkg_idle_wkups }

func hasWindow(_ pid: pid_t) -> Bool {
    guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] else { return false }
    return list.contains { w in
        guard (w[kCGWindowOwnerPID as String] as? Int32) == pid, (w[kCGWindowLayer as String] as? Int) == 0,
              let b = w[kCGWindowBounds as String] as? [String: Double] else { return false }
        return (b["Width"] ?? 0) > 200 && (b["Height"] ?? 0) > 200
    }
}

let process = Process()
process.executableURL = URL(fileURLWithPath: args[1])
process.arguments = Array(args.dropFirst(4))
var env = ProcessInfo.processInfo.environment
env["TESSERA_DATA_DIR"] = args[2]
process.environment = env
process.standardOutput = FileHandle.nullDevice
process.standardError = FileHandle.nullDevice

let start = nowMs()
try process.run()
let pid = process.processIdentifier
func fail(_ why: String) -> Never {
    process.terminate()
    print("{\"error\": \"\(why)\"}")
    exit(1)
}

var windowMs = -1.0
while windowMs < 0 {
    if !process.isRunning { fail("exited before a window") }
    if hasWindow(pid) { windowMs = nowMs() - start }
    else if nowMs() - start > 60_000 { fail("no window in 60 s") }
    else { usleep(2_000) }
}

// Idle: CPU used over the trailing 500 ms stays under 2 % (10 ms), sampled every 50 ms.
var samples: [(Double, Double)] = []
var idleMs = -1.0
while idleMs < 0 {
    guard let u = usage(pid) else { fail("rusage failed") }
    let t = nowMs()
    samples.append((t, cpuMs(u)))
    if let old = samples.last(where: { t - $0.0 >= 500 }), t - start > windowMs + 500, cpuMs(u) - old.1 < 10 {
        idleMs = old.0 - start
    } else if t - start > 120_000 { fail("not idle in 120 s") }
    usleep(50_000)
}
guard let atIdle = usage(pid) else { fail("rusage failed") }
usleep(useconds_t(idleSeconds * 1e6))
guard let after = usage(pid) else { fail("rusage failed") }

let lsof = Process()
lsof.executableURL = URL(fileURLWithPath: "/usr/sbin/lsof")
lsof.arguments = ["-a", "-p", "\(pid)", "-i", "-n", "-P", "-F", "n"]
let pipe = Pipe()
lsof.standardOutput = pipe
lsof.standardError = FileHandle.nullDevice
try lsof.run()
lsof.waitUntilExit()
let sockets = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
    .split(separator: "\n").filter { $0.hasPrefix("n") }.count

process.terminate()
process.waitUntilExit()

let result: [String: Any] = [
    "window_ms": windowMs,
    "idle_ms": idleMs,
    "cpu_to_idle_ms": cpuMs(atIdle),
    // Retired instructions and cycles (whole process), which hold steadier than wall time under load.
    "instructions_to_idle_m": Double(atIdle.ri_instructions) / 1e6,
    "cycles_to_idle_m": Double(atIdle.ri_cycles) / 1e6,
    "idle_instructions_m_per_s": Double(after.ri_instructions - atIdle.ri_instructions) / 1e6 / idleSeconds,
    "idle_cpu_ms_per_s": (cpuMs(after) - cpuMs(atIdle)) / idleSeconds,
    // Retain the historical sum for comparisons. The counters need not be disjoint.
    "idle_interrupt_wakeups_per_s": Double(after.ri_interrupt_wkups - atIdle.ri_interrupt_wkups) / idleSeconds,
    "idle_package_wakeups_per_s": Double(after.ri_pkg_idle_wkups - atIdle.ri_pkg_idle_wkups) / idleSeconds,
    "idle_wakeups_per_s": Double(wakeups(after) - wakeups(atIdle)) / idleSeconds,
    "footprint_mb": Double(after.ri_phys_footprint) / 1_048_576,
    "peak_footprint_mb": Double(after.ri_lifetime_max_phys_footprint) / 1_048_576,
    "disk_read_mb": Double(after.ri_diskio_bytesread) / 1_048_576,
    "disk_written_kb": Double(after.ri_diskio_byteswritten) / 1024,
    "inet_sockets": sockets,
]
let json = try JSONSerialization.data(withJSONObject: result, options: [.sortedKeys])
print(String(decoding: json, as: UTF8.self))
