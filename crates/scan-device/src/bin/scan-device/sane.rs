//! libsane, loaded while running. All the unsafe code is here. Every function of the library is
//! called from one thread only, the one that owns `Sane`, as SANE asks, but for `sane_cancel`:
//! SANE allows that during another call, and drivers that block for a whole page rely on it.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex, MutexGuard};

use libloading::Library;

pub const GOOD: i32 = 0;
pub const UNSUPPORTED: i32 = 1;
pub const CANCELLED: i32 = 2;
pub const BUSY: i32 = 3;
pub const INVAL: i32 = 4;
pub const EOF: i32 = 5;
pub const JAMMED: i32 = 6;
pub const NO_DOCS: i32 = 7;
pub const COVER_OPEN: i32 = 8;
pub const IO_ERROR: i32 = 9;
pub const ACCESS_DENIED: i32 = 11;

const TYPE_BOOL: c_int = 0;
const TYPE_INT: c_int = 1;
const TYPE_FIXED: c_int = 2;
const TYPE_STRING: c_int = 3;
const TYPE_BUTTON: c_int = 4;
const UNIT_PIXEL: c_int = 1;
const UNIT_MM: c_int = 3;
const CAP_SOFT_SELECT: c_int = 1;
const CAP_INACTIVE: c_int = 32;
const CONSTRAINT_RANGE: c_int = 1;
const CONSTRAINT_WORDS: c_int = 2;
const CONSTRAINT_STRINGS: c_int = 3;
const GET_VALUE: c_int = 0;
const SET_VALUE: c_int = 1;
/// SANE's fixed point numbers have 16 bits of fraction.
const FIXED: f64 = 65536.0;
/// No option's value and no option list is longer than this.
const MOST: usize = 4096;

type Handle = *mut c_void;

#[repr(C)]
struct RawDevice {
    name: *const c_char,
    vendor: *const c_char,
    model: *const c_char,
    kind: *const c_char,
}

#[repr(C)]
struct Range {
    min: i32,
    max: i32,
    quant: i32,
}

#[repr(C)]
struct Descriptor {
    name: *const c_char,
    title: *const c_char,
    desc: *const c_char,
    kind: c_int,
    unit: c_int,
    size: c_int,
    cap: c_int,
    constraint_type: c_int,
    /// A range, a word list or a string list, as `constraint_type` says.
    constraint: *const c_void,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Parameters {
    pub format: c_int,
    pub last_frame: c_int,
    pub bytes_per_line: c_int,
    pub pixels_per_line: c_int,
    pub lines: c_int,
    pub depth: c_int,
}

struct Functions {
    exit: unsafe extern "C" fn(),
    get_devices: unsafe extern "C" fn(*mut *const *const RawDevice, c_int) -> c_int,
    open: unsafe extern "C" fn(*const c_char, *mut Handle) -> c_int,
    close: unsafe extern "C" fn(Handle),
    descriptor: unsafe extern "C" fn(Handle, c_int) -> *const Descriptor,
    control: unsafe extern "C" fn(Handle, c_int, c_int, *mut c_void, *mut c_int) -> c_int,
    parameters: unsafe extern "C" fn(Handle, *mut Parameters) -> c_int,
    start: unsafe extern "C" fn(Handle) -> c_int,
    read: unsafe extern "C" fn(Handle, *mut u8, c_int, *mut c_int) -> c_int,
    cancel: unsafe extern "C" fn(Handle),
}

pub struct Sane {
    f: Functions,
    /// Keeps the functions loaded; a backend loaded by itself stays for good.
    _library: Option<Library>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    Pixel,
    Millimeter,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Constraint {
    None,
    Range { min: f64, max: f64 },
    Numbers(Vec<f64>),
    Words(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Bool,
    Int,
    Fixed,
    String,
    Button,
    Other,
}

/// An option as it is now; setting one may change the others.
#[derive(Debug, Clone)]
pub struct Opt {
    index: c_int,
    pub name: String,
    pub kind: Kind,
    pub unit: Unit,
    size: usize,
    pub active: bool,
    pub settable: bool,
    pub constraint: Constraint,
}

/// # Safety
/// `text` is null or points to a string ending in a zero byte.
unsafe fn string(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: not null, and the caller promises the zero byte.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

impl Sane {
    /// `None` when libsane is not there or does not start.
    pub fn load() -> Option<Sane> {
        // SAFETY: loading libsane runs its initializers, which expect nothing of the caller.
        let library = unsafe { Library::new("libsane.so.1") }.ok()?;
        let (f, started) = Sane::start_library(&library, "sane_")?;
        started.then_some(Sane {
            f,
            _library: Some(library),
        })
    }

    /// One backend by itself, without libsane: it is then asked for its list and to open in
    /// one and the same life, so that the numbers it gives its scanners hold. Its names are
    /// without the backend's in front. `None` when it is not installed or does not start.
    pub fn load_backend(backend: &str) -> Option<Sane> {
        let path = backends().join(format!("libsane-{backend}.so.1"));
        // SAFETY: loading a SANE backend runs its initializers, which expect nothing of the caller.
        let library = unsafe { Library::new(path) }.ok()?;
        let (f, started) = Sane::start_library(&library, &format!("sane_{backend}_"))?;
        // Some backends leave threads running that must not lose their code.
        std::mem::forget(library);
        started.then_some(Sane { f, _library: None })
    }

    /// The functions of a library that names them with `prefix`, and whether it started.
    fn start_library(library: &Library, prefix: &str) -> Option<(Functions, bool)> {
        macro_rules! function {
            ($name:literal) => {
                // SAFETY: the types in `Functions` and `init` are those of sane.h.
                *unsafe { library.get(format!("{prefix}{}\0", $name).as_bytes()) }.ok()?
            };
        }
        let init: unsafe extern "C" fn(*mut c_int, *const c_void) -> c_int = function!("init");
        let f = Functions {
            exit: function!("exit"),
            get_devices: function!("get_devices"),
            open: function!("open"),
            close: function!("close"),
            descriptor: function!("get_option_descriptor"),
            control: function!("control_option"),
            parameters: function!("get_parameters"),
            start: function!("start"),
            read: function!("read"),
            cancel: function!("cancel"),
        };
        let mut version = 0;
        // SAFETY: a place for the version, and no password callback, which SANE allows.
        let status = unsafe { init(&mut version, ptr::null()) };
        Some((f, status == GOOD))
    }

    /// Name, vendor, model and kind of every scanner.
    pub fn devices(&self) -> Result<Vec<[String; 4]>, i32> {
        let mut list: *const *const RawDevice = ptr::null();
        // SAFETY: a place for the list; 0 asks for network scanners too.
        let status = unsafe { (self.f.get_devices)(&mut list, 0) };
        if status != GOOD {
            return Err(status);
        }
        // SAFETY: the list just given.
        Ok(unsafe { read_list(list) })
    }

    /// `canceller` can stop the scanner from another thread as long as it is open.
    pub fn open(&self, name: &str, canceller: &Canceller) -> Result<Scanner<'_>, i32> {
        let name = CString::new(name).map_err(|_| INVAL)?;
        let mut handle = ptr::null_mut();
        // SAFETY: a name ending in zero and a place for the handle.
        let status = unsafe { (self.f.open)(name.as_ptr(), &mut handle) };
        if status != GOOD {
            return Err(status);
        }
        *canceller.open() = Some(Open {
            handle,
            cancel: self.f.cancel,
        });
        Ok(Scanner {
            canceller: canceller.clone(),
            sane: self,
            handle,
        })
    }
}

impl Drop for Sane {
    fn drop(&mut self) {
        // SAFETY: every `Scanner` borrows this, so all are closed by now.
        unsafe { (self.f.exit)() }
    }
}

/// Name, vendor, model and kind of every device of a list.
///
/// # Safety
/// `list` is null or a list a backend's `get_devices` gave, not yet let go.
unsafe fn read_list(list: *const *const RawDevice) -> Vec<[String; 4]> {
    let mut out = Vec::new();
    for i in 0..MOST {
        if list.is_null() {
            break;
        }
        // SAFETY: the list ends with a null pointer and stays until the next call.
        let device = unsafe { *list.add(i) };
        if device.is_null() {
            break;
        }
        // SAFETY: a device of the list, its strings ending in zero bytes.
        out.push(unsafe {
            let d = &*device;
            [d.name, d.vendor, d.model, d.kind].map(|s| string(s))
        });
    }
    out
}

/// Where the backends of libsane are.
fn backends() -> PathBuf {
    match std::env::var_os("SCAN_DEVICE_BACKENDS") {
        Some(folder) => folder.into(),
        None => backends_under(Path::new("/usr")),
    }
}

/// Debian's folder for the architecture, or the `lib64` one of Fedora where only that is there.
fn backends_under(usr: &Path) -> PathBuf {
    let debian = usr.join(format!("lib/{}-linux-gnu/sane", std::env::consts::ARCH));
    let fedora = usr.join("lib64/sane");
    if !debian.is_dir() && fedora.is_dir() {
        fedora
    } else {
        debian
    }
}

/// The devices of one backend, loaded by itself, so that no other is waited for. Their names
/// are as libsane knows them. A backend that is not installed has none.
pub fn devices_of(backend: &str) -> Result<Vec<[String; 4]>, i32> {
    if backend.is_empty()
        || !backend
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(INVAL);
    }
    let path = backends().join(format!("libsane-{backend}.so.1"));
    // SAFETY: loading a SANE backend runs its initializers, which expect nothing of the caller.
    let Ok(library) = (unsafe { Library::new(path) }) else {
        return Ok(Vec::new());
    };
    let symbol = |name: &str| format!("sane_{backend}_{name}\0");
    macro_rules! function {
        ($name:literal, $type:ty) => {
            // SAFETY: the types are those of sane.h.
            match unsafe { library.get::<$type>(symbol($name).as_bytes()) } {
                Ok(found) => *found,
                Err(_) => return Ok(Vec::new()),
            }
        };
    }
    let init = function!(
        "init",
        unsafe extern "C" fn(*mut c_int, *const c_void) -> c_int
    );
    let get = function!(
        "get_devices",
        unsafe extern "C" fn(*mut *const *const RawDevice, c_int) -> c_int
    );
    let exit = function!("exit", unsafe extern "C" fn());
    let mut version = 0;
    // SAFETY: as for libsane itself.
    let status = unsafe { init(&mut version, ptr::null()) };
    if status != GOOD {
        return Err(status);
    }
    let mut list: *const *const RawDevice = ptr::null();
    // SAFETY: a place for the list.
    let status = unsafe { get(&mut list, 0) };
    let found = (status == GOOD).then(|| {
        // SAFETY: the list just given.
        let mut found = unsafe { read_list(list) };
        for device in &mut found {
            device[0] = format!("{backend}:{}", device[0]);
        }
        found
    });
    // SAFETY: initialized above and not used again.
    unsafe { exit() };
    // Some backends leave threads running that must not lose their code.
    std::mem::forget(library);
    found.ok_or(status)
}

struct Open {
    handle: Handle,
    cancel: unsafe extern "C" fn(Handle),
}

// SAFETY: the handle is only given to `sane_cancel`, under the lock that closing also takes.
unsafe impl Send for Open {}

/// Stops whatever the open scanner is doing, from any thread.
#[derive(Clone, Default)]
pub struct Canceller(Arc<Mutex<Option<Open>>>);

impl Canceller {
    fn open(&self) -> MutexGuard<'_, Option<Open>> {
        // Nothing done under the lock can leave it half changed.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn cancel(&self) {
        if let Some(open) = self.open().as_ref() {
            // SAFETY: the handle stays open while the lock is held.
            unsafe { (open.cancel)(open.handle) }
        }
    }
}

/// An open scanner.
pub struct Scanner<'a> {
    canceller: Canceller,
    sane: &'a Sane,
    handle: Handle,
}

impl Scanner<'_> {
    /// # Safety
    /// `d` is a descriptor this handle gave.
    unsafe fn constraint(d: &Descriptor) -> Constraint {
        if d.constraint.is_null() {
            return Constraint::None;
        }
        let number = |word: i32| {
            if d.kind == TYPE_FIXED {
                word as f64 / FIXED
            } else {
                word as f64
            }
        };
        match d.constraint_type {
            CONSTRAINT_RANGE => {
                // SAFETY: the constraint type says it points to a range.
                let r = unsafe { &*d.constraint.cast::<Range>() };
                Constraint::Range {
                    min: number(r.min),
                    max: number(r.max),
                }
            }
            CONSTRAINT_WORDS => {
                let words = d.constraint.cast::<i32>();
                // SAFETY: a word list starts with how many follow.
                let count = (unsafe { *words }.max(0) as usize).min(MOST);
                // SAFETY: i is at most the count.
                let all = (1..=count).map(|i| number(unsafe { *words.add(i) }));
                Constraint::Numbers(all.collect())
            }
            CONSTRAINT_STRINGS => {
                let list = d.constraint.cast::<*const c_char>();
                let mut out = Vec::new();
                for i in 0..MOST {
                    // SAFETY: a string list ends with a null pointer.
                    let text = unsafe { *list.add(i) };
                    if text.is_null() {
                        break;
                    }
                    // SAFETY: an entry of the list, ending in zero.
                    out.push(unsafe { string(text) });
                }
                Constraint::Words(out)
            }
            _ => Constraint::None,
        }
    }

    fn option(&self, index: c_int) -> Option<Opt> {
        // SAFETY: an open handle; an index past the end gives null.
        let d = unsafe { (self.sane.f.descriptor)(self.handle, index) };
        // SAFETY: the descriptor stays until the handle is closed.
        let d = unsafe { d.as_ref() }?;
        Some(Opt {
            index,
            // SAFETY: null or a string of the descriptor.
            name: unsafe { string(d.name) },
            kind: match d.kind {
                TYPE_BOOL => Kind::Bool,
                TYPE_INT => Kind::Int,
                TYPE_FIXED => Kind::Fixed,
                TYPE_STRING => Kind::String,
                TYPE_BUTTON => Kind::Button,
                _ => Kind::Other,
            },
            unit: match d.unit {
                UNIT_PIXEL => Unit::Pixel,
                UNIT_MM => Unit::Millimeter,
                _ => Unit::Other,
            },
            size: (d.size.max(0) as usize).min(MOST),
            active: d.cap & CAP_INACTIVE == 0,
            settable: d.cap & CAP_SOFT_SELECT != 0,
            // SAFETY: a descriptor of this handle.
            constraint: unsafe { Self::constraint(d) },
        })
    }

    pub fn options(&self) -> Vec<Opt> {
        (1..MOST as c_int).map_while(|i| self.option(i)).collect()
    }

    /// The option of that name, when it can be used now.
    pub fn find(&self, name: &str) -> Option<Opt> {
        self.options()
            .into_iter()
            .find(|o| o.name == name && o.active)
    }

    fn control(&self, o: &Opt, action: c_int, value: &mut [u64]) -> i32 {
        let mut info = 0;
        // SAFETY: `value` is at least as long as the option's size, and aligned for a word.
        unsafe {
            (self.sane.f.control)(
                self.handle,
                o.index,
                action,
                value.as_mut_ptr().cast(),
                &mut info,
            )
        }
    }

    fn buffer(o: &Opt) -> Vec<u64> {
        vec![0; o.size.div_ceil(8).max(1)]
    }

    /// The current value of a number option.
    pub fn number(&self, o: &Opt) -> Option<f64> {
        if !matches!(o.kind, Kind::Int | Kind::Fixed) || o.size != 4 || !o.active {
            return None;
        }
        let mut value = Self::buffer(o);
        if self.control(o, GET_VALUE, &mut value) != GOOD {
            return None;
        }
        let bytes = value[0].to_ne_bytes();
        let word = i32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64;
        Some(if o.kind == Kind::Fixed {
            word / FIXED
        } else {
            word
        })
    }

    fn set_word(&self, o: &Opt, word: i32) -> i32 {
        let mut value = Self::buffer(o);
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&word.to_ne_bytes());
        value[0] = u64::from_ne_bytes(bytes);
        self.control(o, SET_VALUE, &mut value)
    }

    /// Sets the option of this name from text. A name that is not there, or is not one value,
    /// is `INVAL`.
    pub fn set(&self, name: &str, text: &str) -> i32 {
        let Some(o) = self.find(name).filter(|o| o.settable) else {
            return INVAL;
        };
        match o.kind {
            Kind::String => {
                let mut bytes = text.as_bytes().to_vec();
                if bytes.len() >= o.size || bytes.contains(&0) {
                    return INVAL;
                }
                bytes.resize(o.size.div_ceil(8) * 8, 0);
                let mut value: Vec<u64> = bytes
                    .chunks_exact(8)
                    .map(|c| u64::from_ne_bytes(c.try_into().unwrap_or_default()))
                    .collect();
                self.control(&o, SET_VALUE, &mut value)
            }
            Kind::Bool => match text {
                "yes" | "true" | "1" => self.set_word(&o, 1),
                "no" | "false" | "0" => self.set_word(&o, 0),
                _ => INVAL,
            },
            Kind::Button => self.control(&o, SET_VALUE, &mut Self::buffer(&o)),
            Kind::Int | Kind::Fixed if o.size == 4 => match text.parse::<f64>() {
                Ok(number) => self.set_number(&o, number),
                Err(_) => INVAL,
            },
            _ => INVAL,
        }
    }

    pub fn set_number(&self, o: &Opt, number: f64) -> i32 {
        let number = match o.constraint {
            Constraint::Range { min, max } => number.clamp(min, max.max(min)),
            _ => number,
        };
        match o.kind {
            Kind::Int if o.size == 4 => self.set_word(o, number.round() as i32),
            Kind::Fixed if o.size == 4 => self.set_word(o, (number * FIXED).round() as i32),
            _ => INVAL,
        }
    }

    pub fn start(&self) -> i32 {
        // SAFETY: an open handle.
        unsafe { (self.sane.f.start)(self.handle) }
    }

    pub fn parameters(&self) -> Result<Parameters, i32> {
        let mut parameters = Parameters::default();
        // SAFETY: an open handle and a place laid out as SANE_Parameters.
        let status = unsafe { (self.sane.f.parameters)(self.handle, &mut parameters) };
        if status == GOOD {
            Ok(parameters)
        } else {
            Err(status)
        }
    }

    /// The status, and how much of `into` was filled.
    pub fn read(&self, into: &mut [u8]) -> (i32, usize) {
        let mut got = 0;
        let most = into.len().min(c_int::MAX as usize) as c_int;
        // SAFETY: `into` holds at least `most` bytes.
        let status = unsafe { (self.sane.f.read)(self.handle, into.as_mut_ptr(), most, &mut got) };
        (status, (got.max(0) as usize).min(into.len()))
    }

    /// Ends the scan: after the last page, or to stop one.
    pub fn cancel(&self) {
        self.canceller.cancel();
    }
}

impl Drop for Scanner<'_> {
    fn drop(&mut self) {
        // Held while closing, so that no cancel reaches a handle that is gone.
        let mut open = self.canceller.open();
        *open = None;
        // SAFETY: the handle is open and not used again.
        unsafe { (self.sane.f.close)(self.handle) }
    }
}
