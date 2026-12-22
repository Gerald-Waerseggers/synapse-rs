//! The equalizer and the other effects of synapse-rs, for outputs and microphones that have none of their own.
//!
//! Windows loads this library into the program that plays all sound, once for each output and microphone that it was
//! registered for (see `synapse_rs::effects`). What to do is in a file for each of them, which synapse-rs writes.
//!
//! * [`object`] is what Windows gets to see, and [`follow`] keeps up with the file.
//! * [`chain`] has all effects in a row: [`filter`] the equalizer, [`loudness`] the gate and the normalization, and
//!   [`noise`] the noise reduction.
//!
//! A mistake here would silence the PC. So nothing may panic, and what works with the sound neither waits nor asks for
//! memory.

// The linker would like the two functions at the end to be left out of a list for other programs. Nobody uses that.
#![allow(linker_messages)]

pub mod chain;
pub mod filter;
pub mod follow;
pub mod loudness;
pub mod noise;
pub mod object;

use std::ffi::c_void;
use std::sync::atomic::Ordering;

use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, S_FALSE, S_OK};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

use object::{ALIVE, Effect, Purpose};

/// Makes the objects for one purpose.
#[implement(IClassFactory)]
struct Factory(Purpose);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, wish: *const GUID, result: *mut *mut c_void) -> Result<()> {
        let outer = outer.as_ref().map_or(std::ptr::null_mut(), Interface::as_raw);
        unsafe { Effect::create(self.0, outer, wish, result) }.ok()
    }

    fn LockServer(&self, on: BOOL) -> Result<()> {
        if on.as_bool() {
            ALIVE.fetch_add(1, Ordering::SeqCst)
        } else {
            ALIVE.fetch_sub(1, Ordering::SeqCst)
        };
        Ok(())
    }
}

/// How Windows asks for a class of objects.
///
/// # Safety
/// Windows hands over places that exist.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    wish: *const GUID,
    result: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || wish.is_null() || result.is_null() {
        return E_POINTER;
    }
    unsafe {
        *result = std::ptr::null_mut();
        let Some(purpose) = Purpose::of(&*class) else { return CLASS_E_CLASSNOTAVAILABLE };
        IClassFactory::from(Factory(purpose)).query(&*wish, result)
    }
}

/// Whether Windows can let go of the library.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if ALIVE.load(Ordering::SeqCst) == 0 { S_OK } else { S_FALSE }
}
