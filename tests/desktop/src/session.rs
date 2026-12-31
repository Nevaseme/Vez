// SPDX-License-Identifier: GPL-3.0-or-later
//! Own the private desktop and the job containing the editor and its helpers.
use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    io::{self, Result},
    mem::size_of,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{JobObjects::*, StationsAndDesktops::*, Threading::*},
};

pub fn check(success: i32) -> Result<()> {
    if success == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub struct Session {
    pub desktop: HDESK,
    pub window: HWND,
    pub pid: u32,
    job: HANDLE,
    process: HANDLE,
}

impl Session {
    pub fn launch(exe: &str, args: &str, cwd: &str) -> Result<Self> {
        let path = Path::new(exe);
        if !Path::new(cwd).is_absolute()
            || !path.is_absolute()
            || !path.file_name().is_some_and(|name| {
                name.eq_ignore_ascii_case("zed.exe") || name.eq_ignore_ascii_case("vez.exe")
            })
            || [exe, args, cwd].iter().any(|s| s.contains('\0'))
            || exe.contains('"')
        {
            return Err(io::Error::other(
                "Expected a test editor or CLI in the supplied application folder",
            ));
        }
        let mut name = wide(&format!(
            "VezClickTest-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(exe)
        ));
        let mut command = wide(&format!("\"{exe}\" {args}"));
        let mut session = Self {
            desktop: null_mut(),
            window: null_mut(),
            pid: 0,
            process: null_mut(),
            job: null_mut(),
        };
        // SAFETY: all names and startup buffers live through CreateProcessW.
        // Start suspended so the child cannot escape before joining the job.
        unsafe {
            session.desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, 0x000f01ff, null());
            if session.desktop.is_null() {
                return Err(io::Error::last_os_error());
            }
            session.job = CreateJobObjectW(null(), null());
            if session.job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            check(SetInformationJobObject(
                session.job,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ))?;
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                lpDesktop: name.as_mut_ptr(),
                ..Default::default()
            };
            let mut info = PROCESS_INFORMATION::default();
            check(CreateProcessW(
                wide(exe).as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                // The CLI must not share this driver's JSON command pipe.
                CREATE_SUSPENDED | CREATE_NO_WINDOW,
                null(),
                wide(cwd).as_ptr(),
                &startup,
                &mut info,
            ))?;
            session.process = info.hProcess;
            session.pid = info.dwProcessId;
            let result =
                check(AssignProcessToJobObject(session.job, info.hProcess)).and_then(|_| {
                    if ResumeThread(info.hThread) == u32::MAX {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(())
                    }
                });
            if result.is_err() {
                TerminateProcess(info.hProcess, 1);
            }
            CloseHandle(info.hThread);
            result?;
        }
        Ok(session)
    }

    pub fn exited(&self, timeout: u32) -> Result<bool> {
        // SAFETY: the session owns this process handle until Drop.
        match unsafe { WaitForSingleObject(self.process, timeout) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn wait_command(&self) -> Result<()> {
        if !self.exited(70_000)? {
            return Err(io::Error::other("CLI request timed out"));
        }
        let mut code = 0;
        // SAFETY: the process handle is open and code is a writable DWORD.
        check(unsafe { GetExitCodeProcess(self.process, &mut code) })?;
        if code == 0 {
            Ok(())
        } else {
            Err(io::Error::other(format!("CLI exit {code}")))
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: each handle is owned by this session, never inherited by
        // the test application. Closing the job stops only this test tree.
        unsafe {
            if !self.job.is_null() {
                CloseHandle(self.job);
            }
            if !self.process.is_null() {
                WaitForSingleObject(self.process, 5000);
                CloseHandle(self.process);
            }
            if !self.desktop.is_null() {
                CloseDesktop(self.desktop);
            }
        }
    }
}
