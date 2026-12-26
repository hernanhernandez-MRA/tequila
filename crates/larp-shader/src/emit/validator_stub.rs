//! The non-Windows stand-in for [`super::validator`]. The real validator drives
//! Microsoft's `dxil.dll` through Win32 COM, which does not exist off Windows,
//! so this crate is only compiled there. Making the pack never needs the
//! validator (translated shaders carry the container hash we compute); only
//! `make-pack --check` and the runtime's `--validate` do, and those skip when
//! [`Validator::default_path`] is `None`. Porting `--check` to a Linux `dxc`
//! is the follow-up; until then validation is simply unavailable here.

use std::path::{Path, PathBuf};

/// Never constructed off Windows: [`Validator::load`] always fails.
pub struct Validator;

impl Validator {
    /// No `dxil.dll` on this platform, so callers skip validation.
    pub fn default_path() -> Option<PathBuf> {
        None
    }

    /// The DXIL validator needs Windows' `dxil.dll`; a Linux `dxc` port is the
    /// follow-up.
    pub fn load(_path: Option<&Path>) -> Result<Self, String> {
        Err("the DXIL validator needs Windows dxil.dll (Linux dxc not yet ported)".to_owned())
    }

    /// Unreachable: [`Validator::load`] never succeeds off Windows.
    pub fn validate(&mut self, _container: &mut [u8]) -> Result<(), String> {
        Err("the DXIL validator is unavailable on this platform".to_owned())
    }
}
