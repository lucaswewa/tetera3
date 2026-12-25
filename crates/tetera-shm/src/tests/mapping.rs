//! A mapping in this process, as Tetera's segment was tested, on Windows.

use super::*;
use std::ptr::null_mut;
use windows_sys::Win32::System::JobObjects::CreateJobObjectW;
use windows_sys::Win32::System::Memory::PAGE_READONLY;

/// Name `n` of those a test of `what` takes for itself, which no other test does.
fn own_name(what: &str, n: usize) -> String {
    format!("Local\\tetera-test-{}-{what}-{n}", std::process::id())
}

#[test]
fn a_mapping_is_made_zeroed_in_whole_pages() {
    let one = Mapping::create(1).unwrap();
    assert_eq!(one.bytes(), PAGE);
    assert_eq!(region_at(one.at()).RegionSize, PAGE, "Windows' page");
    let mapping = Mapping::create(PAGE + 1).unwrap();
    assert_eq!(mapping.bytes(), 2 * PAGE);
    assert_eq!(mapping.access(), Access::Write);
    let mut bytes = vec![1_u8; 2 * PAGE];
    mapping.read(0, &mut bytes).unwrap();
    assert!(bytes.iter().all(|&b| b == 0));
}

#[test]
fn only_its_user_and_the_system_may_open_it() {
    // Windows gives a mapping made without security attributes the default DACL of the
    // host's token: its user, or the administrators for an elevated one, the system, and the
    // logon session, to read. No other account, and not everyone.
    let mapping = Mapping::create(1).unwrap();
    let dacl = dacl(mapping.handle());
    let entries = dacl
        .strip_prefix("D:")
        .and_then(|rest| rest.split_once('('))
        .map(|(_, entries)| entries)
        .unwrap_or_else(|| panic!("no entries in the DACL {dacl:?}: anyone may open it"));
    let user = this_user();
    let accounts: Vec<&str> = entries
        .split(['(', ')'])
        .filter(|entry| !entry.is_empty())
        .filter(|entry| entry.starts_with("A;"))
        .map(|entry| entry.rsplit(';').next().unwrap())
        .collect();
    for account in &accounts {
        assert!(
            *account == user
                || *account == "SY"
                || *account == "BA"
                || account.starts_with("S-1-5-5-"),
            "{account} may open it: {dacl}"
        );
    }
    assert!(
        accounts.contains(&user.as_str()) || accounts.contains(&"BA"),
        "its user may open it: {dacl}"
    );
}

/// The DACL of the object `handle` is open for, as SDDL writes it: `D:` and its entries, such
/// as `(A;;0xf001f;;;SY)`, allowing an account rights.
#[allow(unsafe_code)]
fn dacl(handle: HANDLE) -> String {
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
        SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;
    let mut descriptor = null_mut();
    // SAFETY: the handle is open during the call, and Windows writes a descriptor of its own,
    // freed below.
    let got = unsafe {
        GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    assert_eq!(
        got,
        ERROR_SUCCESS,
        "{}",
        io::Error::from_raw_os_error(got as i32)
    );
    let mut text = null_mut();
    // SAFETY: the descriptor is the one Windows gave, and it writes a string of its own, freed
    // below.
    let made = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            null_mut(),
        )
    };
    assert_ne!(made, 0, "{}", io::Error::last_os_error());
    let sddl = owned(text);
    // SAFETY: each was given by Windows to free so, and is freed once.
    unsafe {
        LocalFree(text.cast());
        LocalFree(descriptor);
    }
    sddl
}

/// The SID of this process's user, as SDDL writes one: `S-1-5-21-…`.
#[allow(unsafe_code)]
fn this_user() -> String {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = null_mut();
    // SAFETY: this process's own pseudo-handle, and a token handle written for it, closed below.
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    assert_ne!(opened, 0, "{}", io::Error::last_os_error());
    // Room for any SID, aligned as `TOKEN_USER` is.
    let mut user = [0_u64; 64];
    let mut length = 0;
    // SAFETY: the token is open during the call, and Windows writes at most the buffer's bytes.
    let asked = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            user.as_mut_ptr().cast(),
            size_of_val(&user) as u32,
            &mut length,
        )
    };
    crate::mapping::close(token, "this process's token");
    assert_ne!(asked, 0, "{}", io::Error::last_os_error());
    // SAFETY: Windows wrote a `TOKEN_USER` at the buffer's start, whose SID is in the buffer.
    let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text = null_mut();
    // SAFETY: the SID is in the buffer, which outlives the call, and Windows writes a string of
    // its own, freed below.
    let made = unsafe { ConvertSidToStringSidW(sid, &mut text) };
    assert_ne!(made, 0, "{}", io::Error::last_os_error());
    let sid = owned(text);
    // SAFETY: given by Windows to free so, and freed once.
    unsafe { LocalFree(text.cast()) };
    sid
}

/// The string Windows wrote at `text`, which ends in a NUL.
#[allow(unsafe_code)]
fn owned(text: *const u16) -> String {
    let mut length = 0;
    // SAFETY: the string ends in a NUL, and every unit before it is read once.
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: as above, the `length` units before the NUL.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
}

#[test]
fn each_has_its_own_name_of_this_process_in_the_sessions_namespace() {
    let (a, b) = (Mapping::create(1).unwrap(), Mapping::create(1).unwrap());
    assert_ne!(a.name(), b.name());
    let of_this = format!("Local\\tetera-{}-", std::process::id());
    for mapping in [&a, &b] {
        let n = mapping.name().strip_prefix(&of_this).unwrap();
        assert!(n.parse::<u64>().is_ok(), "{n}");
    }
}

#[test]
#[allow(unsafe_code)]
fn a_name_taken_already_is_passed_over_and_left_as_it_was() {
    let name = |n| own_name("taken", n);
    // Under the first two names: another's mapping, still held, and another kind of object.
    let mut other = Mapping::create_named(8, [name(0)]).unwrap();
    other.write(0, &[42_u8]).unwrap();
    let wide = crate::mapping::wide(&name(1));
    // SAFETY: a job of that name, for a handle no child inherits; `wide` ends in a NUL.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), wide.as_ptr()) };
    assert!(!job.is_null(), "{}", io::Error::last_os_error());
    // SAFETY: the handle is open, and this test's alone: the `OwnedHandle` closes it once.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };

    let made = Mapping::create_named(8, (0..).map(name)).unwrap();
    assert_eq!(made.name(), name(2));
    let mut byte = [9_u8];
    made.read(0, &mut byte).unwrap();
    assert_eq!(byte, [0], "a new one, its own");
    other.read(0, &mut byte).unwrap();
    assert_eq!(byte, [42], "the other's, left as it was");

    // With every name taken, it gives up, saying so, after a few: never for ever.
    let error = Mapping::create_named(8, std::iter::repeat(name(0))).unwrap_err();
    assert!(
        error.message().starts_with(
            "a mapping of 8 bytes can't be made: each name it tried was taken, the last with "
        ),
        "{error}"
    );
    drop(job);
}

#[test]
fn samples_go_in_and_out_where_they_are_said_to_be() {
    let mut mapping = Mapping::create(16).unwrap();
    mapping.write(0, &[1_u16, 2, 3]).unwrap();
    mapping.write(6, &[9_u8]).unwrap();
    mapping.write(8, &[0.5_f32, -2.0]).unwrap();
    let mut bytes = [0_u8; 16];
    mapping.read(0, &mut bytes).unwrap();
    assert_eq!(bytes[..8], [1, 0, 2, 0, 3, 0, 9, 0]);
    let mut floats = [0.0_f32; 2];
    mapping.read(8, &mut floats).unwrap();
    assert_eq!(floats, [0.5, -2.0]);
    // From an odd byte too: a copy needs no alignment.
    let mut word = [0_u16; 1];
    mapping.read(1, &mut word).unwrap();
    assert_eq!(word, [0x0200]);
    // Another view sees the same bytes, as a worker's would.
    let seen = Mapping::open(mapping.name(), 16, Access::Read).unwrap();
    let mut again = [0_u8; 16];
    seen.read(0, &mut again).unwrap();
    assert_eq!(again, bytes);
}

#[test]
fn a_copy_past_the_end_is_refused_and_copies_nothing() {
    let mut mapping = Mapping::create(PAGE).unwrap();
    let past = mapping.write(PAGE - 2, &[1_u16; 2]).unwrap_err();
    assert_eq!(past.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        past.message(),
        "2 samples of 2 bytes from byte 4094 are past a mapping of 4096 bytes"
    );
    assert_eq!(
        message(mapping.write(PAGE, &[1_u8])),
        "1 samples of 1 bytes from byte 4096 are past a mapping of 4096 bytes"
    );
    let mut words = [7_u16; 2];
    assert_eq!(
        message(mapping.read(PAGE - 3, &mut words)),
        "2 samples of 2 bytes from byte 4093 are past a mapping of 4096 bytes"
    );
    assert!(mapping.read(usize::MAX, &mut words).is_err(), "wraps round");
    assert_eq!(words, [7, 7]);
    let mut bytes = vec![1_u8; PAGE];
    mapping.read(0, &mut bytes).unwrap();
    assert!(bytes.iter().all(|&b| b == 0));
    // To its end, and nothing at its end, are inside it.
    mapping.write(PAGE - 2, &[1_u16]).unwrap();
    mapping.write::<u8>(PAGE, &[]).unwrap();
}

#[test]
fn its_name_goes_when_it_drops() {
    let mapping = Mapping::create(1 << 20).unwrap();
    let name = mapping.name().to_owned();
    drop(Mapping::open(&name, 1, Access::Read).unwrap());
    drop(mapping);
    let gone = Mapping::open(&name, 1, Access::Read).unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);
    assert_eq!(gone.message(), format!("no mapping is called {name}"));
}

#[test]
fn one_that_cant_be_made_says_why_and_leaves_no_name() {
    assert_eq!(message(Mapping::create(0)), "a mapping of no bytes");
    assert_eq!(
        message(Mapping::create(usize::MAX)),
        format!(
            "a mapping of {} bytes is more than a process can map",
            usize::MAX
        )
    );
    // More than the machine has: refused as it is made, not as a page is touched.
    let large = own_name("large", 0);
    let error = Mapping::create_named(1 << 46, [large.clone()]).unwrap_err();
    assert!(
        error
            .message()
            .starts_with("a mapping of 70368744177664 bytes can't be made: "),
        "{error}"
    );
    let left = Mapping::open(&large, 1, Access::Read);
    assert_eq!(kind(left), Some(ErrorKind::NotFound), "its name is left");
}

#[test]
fn a_mapping_goes_to_another_thread() {
    let mut mapping = Mapping::create(2).unwrap();
    let mapping = std::thread::spawn(move || {
        mapping.write(0, &[5_u16]).unwrap();
        mapping
    })
    .join()
    .unwrap();
    let mut word = [0_u16];
    mapping.read(0, &mut word).unwrap();
    assert_eq!(word, [5]);
}

#[test]
fn a_workers_view_is_of_a_mapping_that_is_there_and_no_longer_than_it() {
    let mapping = Mapping::create(10).unwrap();
    let name = mapping.name();
    assert_eq!(
        Mapping::open(name, PAGE, Access::Read).unwrap().bytes(),
        PAGE
    );
    assert_eq!(Mapping::open(name, 10, Access::Write).unwrap().bytes(), 10);
    let past = Mapping::open(name, PAGE + 1, Access::Read).unwrap_err();
    assert_eq!(past.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        past.message(),
        format!("{name} holds fewer than 4097 bytes")
    );

    let missing = Mapping::open(&own_name("missing", 0), 1, Access::Read);
    assert_eq!(
        kind(missing),
        Some(ErrorKind::NotFound),
        "nothing is made for it"
    );
    assert_eq!(
        message(Mapping::open(name, 0, Access::Read)),
        format!("a view of no bytes of {name}")
    );
    let nul = Mapping::open("Local\\a\0b", 1, Access::Read);
    assert_eq!(kind(nul), Some(ErrorKind::InvalidArgument));
}

#[test]
fn a_view_to_read_is_never_written() {
    let mut mapping = Mapping::create(4).unwrap();
    mapping.write(0, &[1_u8, 2, 3, 4]).unwrap();
    let mut seen = Mapping::open(mapping.name(), 4, Access::Read).unwrap();
    assert_eq!(seen.access(), Access::Read);
    assert_eq!(
        message(seen.write(0, &[9_u8])),
        format!(
            "{} is mapped here to read alone: it can't be written",
            mapping.name()
        )
    );
    assert_eq!(
        region_at(seen.at()).Protect,
        PAGE_READONLY,
        "by Windows too"
    );
    let mut bytes = [0_u8; 4];
    mapping.read(0, &mut bytes).unwrap();
    assert_eq!(bytes, [1, 2, 3, 4], "as it was given");
}
