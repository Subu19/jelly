//! Asks the system whether a password is right. Runs as a program of its
//! own, `jelly check-password`, because the modules behind it can block, wait
//! on purpose, or crash.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    io::Read,
    path::Path,
    process::ExitCode,
};

const SUCCESS: c_int = 0;
const CONV_ERROR: c_int = 19;
const ASK_HIDDEN: c_int = 1;
const ERROR_TEXT: c_int = 3;
const INFO_TEXT: c_int = 4;
/// What the checker answers besides success and a wrong password.
pub const BROKEN: u8 = 2;

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}

type Talk = extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int;

#[repr(C)]
struct Conversation {
    talk: Talk,
    data: *mut c_void,
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start_confdir(
        service: *const c_char,
        user: *const c_char,
        conversation: *const Conversation,
        folder: *const c_char,
        handle: *mut *mut c_void,
    ) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
}

struct Answers<'a> {
    password: &'a CStr,
    /// What the system wants the user to know.
    said: Vec<String>,
}

/// Answers what the system asks. It frees the answers itself, with `free`.
extern "C" fn talk(
    count: c_int,
    messages: *mut *const Message,
    responses: *mut *mut Response,
    data: *mut c_void,
) -> c_int {
    let Ok(count) = usize::try_from(count) else { return CONV_ERROR };
    // SAFETY: `data` is the `Answers` of `check`, which outlives this call.
    let answers = unsafe { &mut *data.cast::<Answers>() };
    // SAFETY: all zero is a valid list of empty responses.
    let list = unsafe { libc::calloc(count.max(1), size_of::<Response>()) }.cast::<Response>();
    if list.is_null() {
        return CONV_ERROR;
    }
    for at in 0..count {
        // SAFETY: there are `count` messages and as many responses.
        unsafe {
            let message = &**messages.add(at);
            match message.style {
                ASK_HIDDEN => (*list.add(at)).text = libc::strdup(answers.password.as_ptr()),
                ERROR_TEXT | INFO_TEXT if !message.text.is_null() => {
                    let text = CStr::from_ptr(message.text).to_string_lossy();
                    answers.said.push(text.into_owned());
                }
                _ => {}
            }
        }
    }
    // SAFETY: the library gives a place for the list.
    unsafe { *responses = list };
    SUCCESS
}

fn check(
    folder: &CStr,
    service: &CStr,
    user: &CStr,
    password: &CStr,
) -> Result<(bool, Vec<String>), c_int> {
    let mut answers = Answers { password, said: Vec::new() };
    let data = (&raw mut answers).cast();
    let conversation = Conversation { talk, data };
    let mut handle = std::ptr::null_mut();
    // SAFETY: all pointers are valid until `pam_end`.
    let status = unsafe {
        let status = pam_start_confdir(
            service.as_ptr(),
            user.as_ptr(),
            &conversation,
            folder.as_ptr(),
            &mut handle,
        );
        if status != SUCCESS {
            return Err(status);
        }
        let status = pam_authenticate(handle, 0);
        pam_end(handle, status);
        status
    };
    Ok((status == SUCCESS, answers.said))
}

fn user() -> Option<CString> {
    // SAFETY: nothing else in this small program looks up users.
    unsafe {
        let entry = libc::getpwuid(libc::getuid()).as_ref()?;
        Some(CStr::from_ptr(entry.pw_name).to_owned())
    }
}

/// Our own rules if they are installed, else those for logging in.
fn service() -> Option<&'static CStr> {
    [c"jelly", c"system-local-login", c"login"]
        .into_iter()
        .find(|name| Path::new("/etc/pam.d").join(name.to_string_lossy().as_ref()).is_file())
}

/// Reads a password from stdin. Prints what the system has to say about it.
pub fn run() -> ExitCode {
    let mut password = Vec::new();
    let read = std::io::stdin().take(4096).read_to_end(&mut password);
    let (Ok(_), Ok(password), Some(service), Some(user)) =
        (read, CString::new(password), service(), user())
    else {
        return ExitCode::from(BROKEN);
    };
    match check(c"/etc/pam.d", service, &user, &password) {
        Ok((right, said)) => {
            said.iter().for_each(|line| println!("{line}"));
            if right { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Err(code) => {
            println!("the system cannot check passwords (error {code})");
            ExitCode::from(BROKEN)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With rules of our own, so nobody's real account counts failures.
    #[test]
    fn passwords_are_checked_by_the_rules() {
        let dir = std::env::temp_dir().join(format!("jelly-pam-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("right");
        std::fs::write(&script, "#!/bin/sh\nread -r word\n[ \"$word\" = 'tr\u{e4}um süß' ]\n")
            .unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&script, mode).unwrap();
        let rules = format!(
            "auth optional pam_echo.so hello\nauth required pam_exec.so quiet expose_authtok {}\n",
            script.display()
        );
        std::fs::write(dir.join("test"), rules).unwrap();
        let folder = CString::new(dir.to_str().unwrap()).unwrap();
        let ask = |password: &CStr| check(&folder, c"test", c"nobody", password).unwrap();
        assert!(ask(c"träum süß").0);
        assert_eq!(ask(c"träum").0, false);
        assert_eq!(ask(c"").0, false);
        assert_eq!(ask(c"x").1, ["hello"]);
        assert!(!matches!(check(&folder, c"missing", c"nobody", c"x"), Ok((true, _))));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
