// SPDX-License-Identifier: GPL-2.0-only
//
// What the NPU is doing, from what each OS lets an ordinary program read.
//
// Windows: the PnP state of the NPU (cfgmgr32): ACPI\RKCP3576\0 on the
// RK3576, ACPI\RKCP3588\0 on the RK3588. How busy it is, through PDH:
// - rknpu.sys (KMDF, both SoCs): its counters, "RK3576 NPU" (one instance per
//   core) and "RK3576 NPU Memory". They exist only once their manifest has
//   been registered with lodctr, so their absence is a normal answer.
// - rknpumcdm (the RK3588's MCDM driver, 24H2 and later): no counter set of
//   its own; Windows counts its engines like a GPU's, "GPU Engine" instances
//   whose engine type names the NPU ("..._engtype_rk3588 npu core 0"), and
//   its memory as "GPU Adapter Memory" of that adapter.
//
// Linux: the rocket accel node, the module, each NPU core's runtime PM state
// and the NPU rail.

use serde::Serialize;

#[derive(Serialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Core {
    pub name: String,
    /// Linux: runtime PM status ("active", "suspended")
    pub state: Option<String>,
    /// Windows: % Busy Time
    pub busy: Option<f64>,
    /// Windows: Jobs/sec
    pub jobs_per_sec: Option<f64>,
}

#[derive(Serialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NpuStatus {
    pub platform: String,
    /// "started", "problem", "absent" (Windows); "present", "absent" (Linux)
    pub device: String,
    /// Windows: the PnP problem code when device == "problem"
    pub problem: Option<u32>,
    /// Linux: rocket is loaded
    pub driver_loaded: Option<bool>,
    pub cores: Vec<Core>,
    /// Windows: "ok", "absent" (not registered)
    pub counters: String,
    /// Windows: "kmdf" (rknpu.sys's counters), "mcdm" (rknpumcdm's engines)
    pub driver_model: Option<String>,
    pub buffer_bytes: Option<f64>,
    /// Linux: the NPU rail's state
    pub rail: Option<String>,
}

#[cfg(target_os = "linux")]
pub fn status() -> NpuStatus {
    use std::fs;
    let mut s = NpuStatus {
        platform: "linux".into(),
        counters: "n/a".into(),
        ..Default::default()
    };
    let accel = fs::read_dir("/dev/accel")
        .map(|d| {
            d.flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("accel"))
        })
        .unwrap_or(false);
    s.device = if accel { "present" } else { "absent" }.into();
    s.driver_loaded = Some(std::path::Path::new("/sys/module/rocket").exists());
    if let Ok(d) = fs::read_dir("/sys/bus/platform/devices") {
        let mut v: Vec<_> = d
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".npu"))
            .collect();
        v.sort_by_key(|e| e.file_name());
        for e in v {
            let st = fs::read_to_string(e.path().join("power/runtime_status"))
                .ok()
                .map(|x| x.trim().to_string());
            s.cores.push(Core {
                name: e.file_name().to_string_lossy().to_string(),
                state: st,
                ..Default::default()
            });
        }
    }
    if let Ok(d) = fs::read_dir("/sys/class/regulator") {
        for e in d.flatten() {
            let n = fs::read_to_string(e.path().join("name")).unwrap_or_default();
            if n.trim() == "vdd_npu_s0" {
                s.rail = fs::read_to_string(e.path().join("state"))
                    .ok()
                    .map(|x| x.trim().to_string());
            }
        }
    }
    s
}

#[cfg(windows)]
pub fn status() -> NpuStatus {
    let mut s = NpuStatus {
        platform: "windows".into(),
        ..Default::default()
    };
    let dev = match win::devnode("ACPI\\RKCP3576\\0") {
        win::Dev::Absent => win::devnode("ACPI\\RKCP3588\\0"),
        d => d,
    };
    match dev {
        win::Dev::Absent => s.device = "absent".into(),
        win::Dev::Started => s.device = "started".into(),
        win::Dev::Problem(p) => {
            s.device = "problem".into();
            s.problem = Some(p);
        }
    }
    match win::counters() {
        Some((cores, bytes, model)) => {
            s.counters = "ok".into();
            s.cores = cores;
            s.buffer_bytes = bytes;
            s.driver_model = Some(model.into());
        }
        None => s.counters = "absent".into(),
    }
    s
}

/// The firmware publishes an RK3588 NPU (ACPI\RKCP3588), with or without a
/// working driver.
#[cfg(windows)]
pub fn is_rk3588() -> bool {
    !matches!(win::devnode("ACPI\\RKCP3588\\0"), win::Dev::Absent)
}

#[cfg(not(windows))]
pub fn is_rk3588() -> bool {
    false
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn status() -> NpuStatus {
    NpuStatus {
        platform: std::env::consts::OS.into(),
        device: "absent".into(),
        counters: "n/a".into(),
        ..Default::default()
    }
}

/// "luid_0x00000000_0x0000CC98" out of a GPU Engine or GPU Adapter Memory
/// instance name.
#[cfg_attr(not(windows), allow(dead_code))]
fn luid_of(inst: &str) -> Option<&str> {
    let i = inst.find("luid_")?;
    let rest = &inst[i..];
    let end = rest.find("_phys_")?;
    Some(&rest[..end])
}

/// rknpumcdm's cores out of "GPU Engine(*)\Utilization Percentage": the
/// instances whose engine type names an NPU, summed over processes per engine
/// as Task Manager does, named "core0" from "rk3588 npu core 0"; and that
/// adapter's LUID. No such engine: no cores and no LUID.
#[cfg_attr(not(windows), allow(dead_code))]
fn mcdm_cores(engines: &[(String, f64)]) -> (Vec<Core>, Option<String>) {
    let mut cores: Vec<Core> = Vec::new();
    let mut luid = None;
    for (inst, v) in engines {
        let Some(et) = inst.find("_engtype_") else {
            continue;
        };
        let ty = inst[et + "_engtype_".len()..].to_ascii_lowercase();
        if !ty.contains("npu") {
            continue;
        }
        let name = match ty.find("core") {
            Some(c) => ty[c..].replace(' ', ""),
            None => ty.clone(),
        };
        if luid.is_none() {
            luid = luid_of(inst).map(str::to_string);
        }
        match cores.iter_mut().find(|c| c.name == name) {
            Some(c) => *c.busy.get_or_insert(0.0) += *v,
            None => cores.push(Core {
                name,
                busy: Some(*v),
                ..Default::default()
            }),
        }
    }
    for c in &mut cores {
        if let Some(b) = c.busy.as_mut() {
            *b = b.min(100.0);
        }
    }
    cores.sort_by(|a, b| a.name.cmp(&b.name));
    (cores, luid)
}

#[cfg(windows)]
mod win {
    use super::Core;
    use std::ffi::c_void;
    use std::sync::Mutex;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // ---- cfgmgr32 ----------------------------------------------------------

    const CR_SUCCESS: u32 = 0;
    const DN_STARTED: u32 = 0x0000_0008;
    const DN_HAS_PROBLEM: u32 = 0x0000_0400;

    #[link(name = "cfgmgr32")]
    extern "system" {
        fn CM_Locate_DevNodeW(dev: *mut u32, id: *const u16, flags: u32) -> u32;
        fn CM_Get_DevNode_Status(status: *mut u32, problem: *mut u32, dev: u32, flags: u32) -> u32;
    }

    pub enum Dev {
        Absent,
        Started,
        Problem(u32),
    }

    pub fn devnode(id: &str) -> Dev {
        let w = wide(id);
        let mut dn = 0u32;
        let mut st = 0u32;
        let mut pr = 0u32;
        // SAFETY: valid out pointers and a NUL-terminated id
        unsafe {
            if CM_Locate_DevNodeW(&mut dn, w.as_ptr(), 0) != CR_SUCCESS {
                return Dev::Absent;
            }
            if CM_Get_DevNode_Status(&mut st, &mut pr, dn, 0) != CR_SUCCESS {
                return Dev::Problem(0);
            }
        }
        if st & DN_HAS_PROBLEM != 0 {
            Dev::Problem(pr)
        } else if st & DN_STARTED != 0 {
            Dev::Started
        } else {
            Dev::Problem(pr)
        }
    }

    // ---- PDH ---------------------------------------------------------------

    type PdhHandle = isize;
    const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
    const PDH_MORE_DATA: u32 = 0x8000_07D2;
    const ERROR_SUCCESS: u32 = 0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FmtValue {
        cstatus: u32,
        value: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FmtItem {
        name: *const u16,
        value: FmtValue,
    }

    #[link(name = "pdh")]
    extern "system" {
        fn PdhOpenQueryW(source: *const u16, user: usize, query: *mut PdhHandle) -> u32;
        fn PdhAddEnglishCounterW(
            query: PdhHandle,
            path: *const u16,
            user: usize,
            counter: *mut PdhHandle,
        ) -> u32;
        fn PdhCollectQueryData(query: PdhHandle) -> u32;
        fn PdhGetFormattedCounterArrayW(
            counter: PdhHandle,
            format: u32,
            size: *mut u32,
            count: *mut u32,
            items: *mut c_void,
        ) -> u32;
        fn PdhGetFormattedCounterValue(
            counter: PdhHandle,
            format: u32,
            kind: *mut u32,
            value: *mut FmtValue,
        ) -> u32;
        fn PdhCloseQuery(query: PdhHandle) -> u32;
    }

    struct Query {
        q: PdhHandle,
        /// rknpu.sys's counters, when registered
        busy: Option<PdhHandle>,
        jobs: Option<PdhHandle>,
        bytes: Option<PdhHandle>,
        /// every adapter's engines and memory, for rknpumcdm
        engines: Option<PdhHandle>,
        shared: Option<PdhHandle>,
    }

    impl Drop for Query {
        fn drop(&mut self) {
            // SAFETY: our own query handle
            unsafe {
                PdhCloseQuery(self.q);
            }
        }
    }

    /// Kept open between polls: rates and % Busy Time need two samples.
    static QUERY: Mutex<Option<Query>> = Mutex::new(None);

    fn open() -> Option<Query> {
        // SAFETY: documented PDH calls with valid out pointers
        unsafe {
            let mut q: PdhHandle = 0;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != ERROR_SUCCESS {
                return None;
            }
            let add = |path: &str| -> Option<PdhHandle> {
                let w = wide(path);
                let mut c: PdhHandle = 0;
                // SAFETY: q is open, w is NUL-terminated
                (unsafe { PdhAddEnglishCounterW(q, w.as_ptr(), 0, &mut c) } == ERROR_SUCCESS)
                    .then_some(c)
            };
            let busy = add("\\RK3576 NPU(*)\\% Busy Time");
            let jobs = add("\\RK3576 NPU(*)\\Jobs/sec");
            let bytes = add("\\RK3576 NPU Memory\\Buffer Bytes");
            let engines = add("\\GPU Engine(*)\\Utilization Percentage");
            let shared = add("\\GPU Adapter Memory(*)\\Shared Usage");
            if busy.is_none() && engines.is_none() {
                PdhCloseQuery(q);
                return None;
            }
            PdhCollectQueryData(q);
            Some(Query {
                q,
                busy,
                jobs,
                bytes,
                engines,
                shared,
            })
        }
    }

    fn array(counter: PdhHandle) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        // SAFETY: the buffer is sized by PDH's first call and 8-aligned
        unsafe {
            let mut size = 0u32;
            let mut count = 0u32;
            let r = PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                std::ptr::null_mut(),
            );
            if r != PDH_MORE_DATA || size == 0 {
                return out;
            }
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let r = PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                buf.as_mut_ptr() as *mut c_void,
            );
            if r != ERROR_SUCCESS {
                return out;
            }
            let items = std::slice::from_raw_parts(buf.as_ptr() as *const FmtItem, count as usize);
            for it in items {
                let mut n = 0usize;
                while *it.name.add(n) != 0 {
                    n += 1;
                }
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(it.name, n));
                if name != "_Total" {
                    out.push((name, it.value.value));
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The cores, the NPU's buffer bytes, and which driver model they came
    /// from: rknpu.sys's counters when they have instances, else rknpumcdm's
    /// engines.
    pub fn counters() -> Option<(Vec<Core>, Option<f64>, &'static str)> {
        let mut g = QUERY.lock().unwrap();
        if g.is_none() {
            *g = open();
        }
        let q = g.as_ref()?;
        // SAFETY: our own query
        if unsafe { PdhCollectQueryData(q.q) } != ERROR_SUCCESS {
            *g = None;
            return None;
        }
        if let Some(busy) = q.busy {
            let busy = array(busy);
            if !busy.is_empty() {
                let jobs = q.jobs.map(array).unwrap_or_default();
                let cores = busy
                    .iter()
                    .map(|(n, b)| Core {
                        name: n.clone(),
                        busy: Some(*b),
                        jobs_per_sec: jobs.iter().find(|(m, _)| m == n).map(|(_, j)| *j),
                        state: None,
                    })
                    .collect();
                let bytes = q.bytes.and_then(|h| {
                    let mut v = FmtValue {
                        cstatus: 0,
                        value: 0.0,
                    };
                    let mut kind = 0u32;
                    // SAFETY: valid out pointers
                    (unsafe { PdhGetFormattedCounterValue(h, PDH_FMT_DOUBLE, &mut kind, &mut v) }
                        == ERROR_SUCCESS)
                        .then_some(v.value)
                });
                return Some((cores, bytes, "kmdf"));
            }
        }
        let (cores, luid) = super::mcdm_cores(&array(q.engines?));
        let luid = luid?;
        let bytes = q.shared.map(|h| {
            array(h)
                .iter()
                .filter(|(n, _)| super::luid_of(n) == Some(luid.as_str()))
                .map(|(_, v)| *v)
                .sum()
        });
        Some((cores, bytes, "mcdm"))
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn layout() {
            // PDH_FMT_COUNTERVALUE_ITEM_W on 64-bit: a pointer, then a
            // 16-byte PDH_FMT_COUNTERVALUE
            assert_eq!(std::mem::size_of::<super::FmtItem>(), 24);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcdm_engines_are_cores() {
        let e = vec![
            (
                "pid_100_luid_0x00000000_0x0000C7F6_phys_0_eng_0_engtype_3D".to_string(),
                40.0,
            ),
            (
                "pid_200_luid_0x00000000_0x0000CC98_phys_0_eng_1_engtype_rk3588 npu core 1"
                    .to_string(),
                3.0,
            ),
            (
                "pid_100_luid_0x00000000_0x0000CC98_phys_0_eng_0_engtype_rk3588 npu core 0"
                    .to_string(),
                6.5,
            ),
            (
                "pid_200_luid_0x00000000_0x0000CC98_phys_0_eng_0_engtype_rk3588 npu core 0"
                    .to_string(),
                1.5,
            ),
            (
                "pid_100_luid_0x00000000_0x0000CC98_phys_0_eng_3_engtype_Copy".to_string(),
                9.0,
            ),
        ];
        let (cores, luid) = mcdm_cores(&e);
        assert_eq!(luid.as_deref(), Some("luid_0x00000000_0x0000CC98"));
        let names: Vec<_> = cores.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["core0", "core1"]);
        assert_eq!(cores[0].busy, Some(8.0));
        assert_eq!(cores[1].busy, Some(3.0));
    }

    #[test]
    fn no_npu_engine_no_cores() {
        let e = vec![(
            "pid_1_luid_0x00000000_0x0000C7F6_phys_0_eng_0_engtype_3D".to_string(),
            50.0,
        )];
        let (cores, luid) = mcdm_cores(&e);
        assert!(cores.is_empty());
        assert!(luid.is_none());
    }
}
