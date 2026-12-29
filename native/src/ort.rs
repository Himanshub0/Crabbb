#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::ffi::{c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, Weak};

use crate::win32::{
    wide, FreeLibrary, GetModuleFileNameW, GetProcAddress, LoadLibraryW, SetDllDirectoryW,
    HMODULE,
};

const ORT_API_VERSION: u32 = 32;
const ORT_LOGGING_LEVEL_ERROR: i32 = 3;
const ORT_ENABLE_ALL: i32 = 99;
const ORT_DEVICE_ALLOCATOR: i32 = 0;
const ORT_MEM_TYPE_DEFAULT: i32 = 0;

pub const ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT: i32 = 1;
pub const ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64: i32 = 7;

#[repr(C)]
struct OrtApiBase {
    get_api: unsafe extern "system" fn(version: u32) -> *const *const c_void,
    get_version_string: unsafe extern "system" fn() -> *const i8,
}

type FnOrtGetApiBase = unsafe extern "system" fn() -> *const OrtApiBase;

type FnGetErrorMessage = unsafe extern "system" fn(*const c_void) -> *const i8;
type FnCreateEnv = unsafe extern "system" fn(i32, *const i8, *mut *mut c_void) -> *mut c_void;
type FnCreateSession =
    unsafe extern "system" fn(*const c_void, *const u16, *const c_void, *mut *mut c_void) -> *mut c_void;
type FnRun = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    *const *const i8,
    *const *const c_void,
    usize,
    *const *const i8,
    usize,
    *mut *mut c_void,
) -> *mut c_void;
type FnCreateSessionOptions = unsafe extern "system" fn(*mut *mut c_void) -> *mut c_void;
type FnSessionOptOnly = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
type FnSessionOptInt = unsafe extern "system" fn(*mut c_void, i32) -> *mut c_void;
type FnCreateTensorWithData = unsafe extern "system" fn(
    *const c_void,
    *mut c_void,
    usize,
    *const i64,
    usize,
    i32,
    *mut *mut c_void,
) -> *mut c_void;
type FnGetTensorMutableData = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> *mut c_void;
type FnGetTensorTypeAndShape =
    unsafe extern "system" fn(*const c_void, *mut *mut c_void) -> *mut c_void;
type FnGetDimensionsCount = unsafe extern "system" fn(*const c_void, *mut usize) -> *mut c_void;
type FnGetDimensions = unsafe extern "system" fn(*const c_void, *mut i64, usize) -> *mut c_void;
type FnCreateCpuMemoryInfo =
    unsafe extern "system" fn(i32, i32, *mut *mut c_void) -> *mut c_void;
type FnRelease = unsafe extern "system" fn(*mut c_void);

#[derive(Clone, Copy)]
struct OrtFns {
    get_error_message: FnGetErrorMessage,
    create_env: FnCreateEnv,
    create_session: FnCreateSession,
    run: FnRun,
    create_session_options: FnCreateSessionOptions,
    disable_mem_pattern: FnSessionOptOnly,
    disable_cpu_mem_arena: FnSessionOptOnly,
    set_graph_opt_level: FnSessionOptInt,
    set_intra_op_threads: FnSessionOptInt,
    set_inter_op_threads: FnSessionOptInt,
    create_tensor_with_data: FnCreateTensorWithData,
    get_tensor_mutable_data: FnGetTensorMutableData,
    get_tensor_type_and_shape: FnGetTensorTypeAndShape,
    get_dimensions_count: FnGetDimensionsCount,
    get_dimensions: FnGetDimensions,
    create_cpu_memory_info: FnCreateCpuMemoryInfo,
    release_env: FnRelease,
    release_status: FnRelease,
    release_memory_info: FnRelease,
    release_session: FnRelease,
    release_value: FnRelease,
    release_tensor_type_and_shape_info: FnRelease,
    release_session_options: FnRelease,
}

unsafe fn slot<T>(table: *const *const c_void, idx: usize) -> T {
    let ptr = *table.add(idx);
    std::mem::transmute_copy(&ptr)
}

impl OrtFns {
    // Verified against vendor/onnxruntime/include/onnxruntime_c_api.h ORT_API_VERSION = 32
    unsafe fn from_table(table: *const *const c_void) -> Self {
        Self {
            get_error_message: slot(table, 2),
            create_env: slot(table, 3),
            create_session: slot(table, 7),
            run: slot(table, 9),
            create_session_options: slot(table, 10),
            disable_mem_pattern: slot(table, 17),
            disable_cpu_mem_arena: slot(table, 19),
            set_graph_opt_level: slot(table, 23),
            set_intra_op_threads: slot(table, 24),
            set_inter_op_threads: slot(table, 25),
            create_tensor_with_data: slot(table, 49),
            get_tensor_mutable_data: slot(table, 51),
            get_dimensions_count: slot(table, 61),
            get_dimensions: slot(table, 62),
            get_tensor_type_and_shape: slot(table, 65),
            create_cpu_memory_info: slot(table, 69),
            release_env: slot(table, 92),
            release_status: slot(table, 93),
            release_memory_info: slot(table, 94),
            release_session: slot(table, 95),
            release_value: slot(table, 96),
            release_tensor_type_and_shape_info: slot(table, 99),
            release_session_options: slot(table, 100),
        }
    }

    unsafe fn check(&self, status: *mut c_void) -> Result<(), String> {
        if status.is_null() {
            return Ok(());
        }
        let msg_ptr = (self.get_error_message)(status);
        let msg = if msg_ptr.is_null() {
            "Unknown ONNX Runtime error".to_string()
        } else {
            CStr::from_ptr(msg_ptr).to_string_lossy().into_owned()
        };
        (self.release_status)(status);
        Err(msg)
    }
}

pub struct OrtRuntime {
    module: HMODULE,
    fns: OrtFns,
    env: *mut c_void,
    mem_info: *mut c_void,
}

unsafe impl Send for OrtRuntime {}
unsafe impl Sync for OrtRuntime {}

impl OrtRuntime {
    pub fn load() -> Result<Arc<Self>, String> {
        let dll_path = find_onnxruntime_dll_path()
            .ok_or_else(|| "onnxruntime.dll missing".to_string())?;
        unsafe {
            if let Some(dir) = dll_path.parent() {
                let dir_w = wide(&dir.to_string_lossy());
                SetDllDirectoryW(dir_w.as_ptr());
            }
            let dll_w = wide(&dll_path.to_string_lossy());
            let module = LoadLibraryW(dll_w.as_ptr());
            if module == 0 {
                return Err(format!("Failed to load {}", dll_path.display()));
            }
            let proc = GetProcAddress(module, b"OrtGetApiBase\0".as_ptr());
            if proc.is_null() {
                FreeLibrary(module);
                return Err("Missing OrtGetApiBase in onnxruntime.dll".to_string());
            }
            let get_base: FnOrtGetApiBase = std::mem::transmute(proc);
            let base = get_base();
            if base.is_null() {
                FreeLibrary(module);
                return Err("OrtGetApiBase returned null".to_string());
            }
            let mut api_table = ((*base).get_api)(ORT_API_VERSION);
            if api_table.is_null() {
                api_table = ((*base).get_api)(24);
            }
            if api_table.is_null() {
                FreeLibrary(module);
                return Err("Unsupported onnxruntime.dll API version".to_string());
            }

            let fns = OrtFns::from_table(api_table);
            let log_id = CString::new("crabb").unwrap();
            let mut env: *mut c_void = null_mut();
            if let Err(e) = fns.check((fns.create_env)(
                ORT_LOGGING_LEVEL_ERROR,
                log_id.as_ptr(),
                &mut env,
            )) {
                FreeLibrary(module);
                return Err(format!("ORT CreateEnv failed: {e}"));
            }

            let mut mem_info: *mut c_void = null_mut();
            if let Err(e) = fns.check((fns.create_cpu_memory_info)(
                ORT_DEVICE_ALLOCATOR,
                ORT_MEM_TYPE_DEFAULT,
                &mut mem_info,
            )) {
                (fns.release_env)(env);
                FreeLibrary(module);
                return Err(format!("ORT CreateCpuMemoryInfo failed: {e}"));
            }

            Ok(Arc::new(Self {
                module,
                fns,
                env,
                mem_info,
            }))
        }
    }

    pub fn create_session(
        self: &Arc<Self>,
        model_path: &Path,
        intra_threads: i32,
    ) -> Result<OrtSession, String> {
        unsafe {
            let mut opts: *mut c_void = null_mut();
            self.fns
                .check((self.fns.create_session_options)(&mut opts))?;

            let setup_res = (|| -> Result<(), String> {
                // Spec v2 strict RAM controls: disable CPU arena pre-allocation & memory pattern hoarding
                self.fns.check((self.fns.disable_cpu_mem_arena)(opts))?;
                self.fns.check((self.fns.disable_mem_pattern)(opts))?;
                self.fns
                    .check((self.fns.set_intra_op_threads)(opts, intra_threads.max(1)))?;
                self.fns.check((self.fns.set_inter_op_threads)(opts, 1))?;
                self.fns
                    .check((self.fns.set_graph_opt_level)(opts, ORT_ENABLE_ALL))?;
                Ok(())
            })();

            if let Err(e) = setup_res {
                (self.fns.release_session_options)(opts);
                return Err(e);
            }

            let path_w = wide(&model_path.to_string_lossy());
            let mut session: *mut c_void = null_mut();
            let create_res = self.fns.check((self.fns.create_session)(
                self.env,
                path_w.as_ptr(),
                opts,
                &mut session,
            ));
            (self.fns.release_session_options)(opts);
            create_res?;

            Ok(OrtSession {
                rt: Arc::clone(self),
                session,
            })
        }
    }
}

impl Drop for OrtRuntime {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_info.is_null() {
                (self.fns.release_memory_info)(self.mem_info);
                self.mem_info = null_mut();
            }
            if !self.env.is_null() {
                (self.fns.release_env)(self.env);
                self.env = null_mut();
            }
            if self.module != 0 {
                FreeLibrary(self.module);
                self.module = 0;
            }
        }
    }
}

pub struct OrtValueGuard {
    rt: Arc<OrtRuntime>,
    val: *mut c_void,
}

impl OrtValueGuard {
    pub fn from_f32_slice(
        rt: &Arc<OrtRuntime>,
        dims: &[i64],
        data: &[f32],
    ) -> Result<Self, String> {
        let byte_len = std::mem::size_of_val(data);
        unsafe {
            let mut val: *mut c_void = null_mut();
            rt.fns.check((rt.fns.create_tensor_with_data)(
                rt.mem_info,
                data.as_ptr() as *mut c_void,
                byte_len,
                dims.as_ptr(),
                dims.len(),
                ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT,
                &mut val,
            ))?;
            Ok(Self {
                rt: Arc::clone(rt),
                val,
            })
        }
    }

    pub fn from_i64_slice(
        rt: &Arc<OrtRuntime>,
        dims: &[i64],
        data: &[i64],
    ) -> Result<Self, String> {
        let byte_len = std::mem::size_of_val(data);
        let shape_ptr = if dims.is_empty() {
            null()
        } else {
            dims.as_ptr()
        };
        unsafe {
            let mut val: *mut c_void = null_mut();
            rt.fns.check((rt.fns.create_tensor_with_data)(
                rt.mem_info,
                data.as_ptr() as *mut c_void,
                byte_len,
                shape_ptr,
                dims.len(),
                ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64,
                &mut val,
            ))?;
            Ok(Self {
                rt: Arc::clone(rt),
                val,
            })
        }
    }

    pub fn dims(&self) -> Result<Vec<i64>, String> {
        unsafe {
            let mut info: *mut c_void = null_mut();
            self.rt
                .fns
                .check((self.rt.fns.get_tensor_type_and_shape)(self.val, &mut info))?;
            let mut ndims = 0usize;
            let count_res = self
                .rt
                .fns
                .check((self.rt.fns.get_dimensions_count)(info, &mut ndims));
            if let Err(e) = count_res {
                (self.rt.fns.release_tensor_type_and_shape_info)(info);
                return Err(e);
            }
            let mut out = vec![0i64; ndims];
            let dims_res = if ndims > 0 {
                self.rt
                    .fns
                    .check((self.rt.fns.get_dimensions)(info, out.as_mut_ptr(), ndims))
            } else {
                Ok(())
            };
            (self.rt.fns.release_tensor_type_and_shape_info)(info);
            dims_res?;
            Ok(out)
        }
    }

    pub fn as_f32_slice(&self) -> Result<&[f32], String> {
        let dims = self.dims()?;
        let elems: usize = dims.iter().map(|&d| d.max(0) as usize).product();
        if elems == 0 {
            return Ok(&[]);
        }
        unsafe {
            let mut ptr: *mut c_void = null_mut();
            self.rt
                .fns
                .check((self.rt.fns.get_tensor_mutable_data)(self.val, &mut ptr))?;
            if ptr.is_null() {
                return Err("Null tensor data pointer".to_string());
            }
            Ok(std::slice::from_raw_parts(ptr as *const f32, elems))
        }
    }

    pub fn as_i64_slice(&self) -> Result<&[i64], String> {
        let dims = self.dims()?;
        let elems: usize = dims.iter().map(|&d| d.max(0) as usize).product();
        if elems == 0 {
            return Ok(&[]);
        }
        unsafe {
            let mut ptr: *mut c_void = null_mut();
            self.rt
                .fns
                .check((self.rt.fns.get_tensor_mutable_data)(self.val, &mut ptr))?;
            if ptr.is_null() {
                return Err("Null tensor data pointer".to_string());
            }
            Ok(std::slice::from_raw_parts(ptr as *const i64, elems))
        }
    }
}

impl Drop for OrtValueGuard {
    fn drop(&mut self) {
        if !self.val.is_null() {
            unsafe {
                (self.rt.fns.release_value)(self.val);
                self.val = null_mut();
            }
        }
    }
}

pub struct OrtSession {
    rt: Arc<OrtRuntime>,
    session: *mut c_void,
}

unsafe impl Send for OrtSession {}

impl OrtSession {
    pub fn run(
        &mut self,
        input_names: &[&CStr],
        inputs: &[&OrtValueGuard],
        output_names: &[&CStr],
    ) -> Result<Vec<OrtValueGuard>, String> {
        if input_names.len() != inputs.len() {
            return Err("Mismatched input names/values".to_string());
        }
        let in_name_ptrs: Vec<*const i8> = input_names.iter().map(|c| c.as_ptr()).collect();
        let in_val_ptrs: Vec<*const c_void> = inputs.iter().map(|v| v.val as *const c_void).collect();
        let out_name_ptrs: Vec<*const i8> = output_names.iter().map(|c| c.as_ptr()).collect();
        let mut raw_outputs: Vec<*mut c_void> = vec![null_mut(); output_names.len()];

        unsafe {
            let res = self.rt.fns.check((self.rt.fns.run)(
                self.session,
                null(),
                in_name_ptrs.as_ptr(),
                in_val_ptrs.as_ptr(),
                in_val_ptrs.len(),
                out_name_ptrs.as_ptr(),
                out_name_ptrs.len(),
                raw_outputs.as_mut_ptr(),
            ));
            if let Err(e) = res {
                for ptr in raw_outputs {
                    if !ptr.is_null() {
                        (self.rt.fns.release_value)(ptr);
                    }
                }
                return Err(e);
            }
        }

        Ok(raw_outputs
            .into_iter()
            .map(|val| OrtValueGuard {
                rt: Arc::clone(&self.rt),
                val,
            })
            .collect())
    }
}

impl Drop for OrtSession {
    fn drop(&mut self) {
        if !self.session.is_null() {
            unsafe {
                (self.rt.fns.release_session)(self.session);
                self.session = null_mut();
            }
        }
    }
}

fn exe_dir() -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetModuleFileNameW(0, buf.as_mut_ptr(), buf.len() as u32) };
    if len == 0 {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&s).parent().map(|p| p.to_path_buf())
}

pub fn candidate_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut push_ancestors = |start: PathBuf| {
        roots.push(start.clone());
        let mut cur = start.as_path();
        for _ in 0..8 {
            if let Some(parent) = cur.parent() {
                roots.push(parent.to_path_buf());
                cur = parent;
            }
        }
    };
    if let Some(dir) = exe_dir() {
        push_ancestors(dir);
    }
    if let Ok(cwd) = std::env::current_dir() {
        push_ancestors(cwd);
    }
    roots
}

static SHARED_ORT: Mutex<Option<Weak<OrtRuntime>>> = Mutex::new(None);

/// Shares one process-wide OrtEnv/HMODULE across Silero VAD and Moonshine while still unloading cleanly when unused.
pub fn shared_ort_runtime() -> Result<Arc<OrtRuntime>, String> {
    let mut guard = SHARED_ORT
        .lock()
        .map_err(|_| "ORT runtime mutex poisoned".to_string())?;
    if let Some(weak) = guard.as_ref() {
        if let Some(rt) = weak.upgrade() {
            return Ok(rt);
        }
    }
    let rt = OrtRuntime::load()?;
    *guard = Some(Arc::downgrade(&rt));
    Ok(rt)
}

#[inline]
pub fn cstr_lit(bytes: &'static [u8]) -> &'static CStr {
    CStr::from_bytes_with_nul(bytes).expect("null-terminated literal")
}

pub fn find_onnxruntime_dll_path() -> Option<PathBuf> {
    for root in candidate_roots() {
        let direct = root.join("onnxruntime.dll");
        if direct.is_file() {
            return Some(direct);
        }
        let vendored = root
            .join("vendor")
            .join("onnxruntime")
            .join("lib")
            .join("onnxruntime.dll");
        if vendored.is_file() {
            return Some(vendored);
        }
    }
    None
}

pub fn find_model_asset(rel: &str) -> Option<PathBuf> {
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let p = Path::new(&local_app).join("Crabb").join("models").join(rel);
        if p.exists() {
            return Some(p);
        }
    }
    for root in candidate_roots() {
        for base in [root.clone(), root.join("models")] {
            let p = base.join(rel);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}
