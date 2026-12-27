//! AppKit's Touch Bar finder can raise while it stops observing the responder
//! chain ("Cannot remove an observer ... for the key path \"nextResponder\"").
//! The exception reaches a Rust frame and aborts the process, so it is caught
//! and logged instead.

use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use std::{ffi::CStr, sync::OnceLock};

type Invalidate = unsafe extern "C-unwind" fn(*mut AnyObject, Sel);

static ORIGINAL: OnceLock<Invalidate> = OnceLock::new();

unsafe extern "C-unwind" fn guarded(this: *mut AnyObject, selector: Sel) {
    let Some(original) = ORIGINAL.get() else {
        return;
    };
    let call = std::panic::AssertUnwindSafe(|| unsafe { original(this, selector) });
    if let Err(exception) = objc2::exception::catch(call) {
        log::warn!("ignored an AppKit exception in {selector:?}: {exception:?}");
    }
}

/// Makes `class`'s `selector`, a method without arguments, swallow exceptions.
fn guard(class: &CStr, selector: Sel) -> bool {
    let Some(method) = AnyClass::get(class).and_then(|class| class.instance_method(selector)) else {
        return false;
    };
    // SAFETY: both functions have the signature of a method without arguments.
    unsafe {
        let original = std::mem::transmute::<Imp, Invalidate>(method.implementation());
        if ORIGINAL.set(original).is_err() {
            return false;
        }
        method.set_implementation(std::mem::transmute::<Invalidate, Imp>(guarded));
    }
    true
}

pub(crate) fn install() {
    if !guard(c"_NSTouchBarFinderObservation", objc2::sel!(invalidate)) {
        log::debug!("no Touch Bar observation to guard");
    }
}

#[cfg(test)]
mod tests {
    use objc2::rc::Retained;
    use objc2::{ClassType, define_class, msg_send};
    use objc2_foundation::NSObject;

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "GPUITouchBarGuardProbe"]
        struct Probe;

        impl Probe {
            #[unsafe(method(invalidate))]
            fn invalidate(&self) {
                // an out of range index raises NSRangeException, as AppKit does
                let array = objc2_foundation::NSArray::<NSObject>::new();
                let _: Retained<NSObject> = unsafe { msg_send![&*array, objectAtIndex: 1usize] };
            }
        }
    );

    #[test]
    fn swallows_the_exception() {
        let probe: Retained<Probe> = unsafe { msg_send![Probe::class(), new] };
        assert!(super::guard(c"GPUITouchBarGuardProbe", objc2::sel!(invalidate)));
        let () = unsafe { msg_send![&*probe, invalidate] };
    }
}
