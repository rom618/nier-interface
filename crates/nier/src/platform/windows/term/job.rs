use super::super::handle;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::OwnedHandle;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

const POLL: Duration = Duration::from_millis(20);

/// Holds every process of one session. Nothing may leave it, and its processes die with its last handle.
pub struct Job(OwnedHandle);

impl Job {
    pub fn new() -> io::Result<Self> {
        // SAFETY: no name and no attributes; the handle is not inheritable.
        let job = handle::owned(unsafe { CreateJobObjectW(null(), null()) })?;
        // SAFETY: zero is a valid value of this plain structure.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        // SAFETY: `limits` is of the class and size given.
        handle::check(unsafe { SetInformationJobObject(handle::raw(&job), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) })?;
        Ok(Self(job))
    }

    pub fn raw(&self) -> HANDLE {
        handle::raw(&self.0)
    }

    /// Includes the processes of jobs nested in this one.
    pub fn contains(&self, process: &OwnedHandle) -> io::Result<bool> {
        let mut inside = 0;
        // SAFETY: both handles are open and `inside` is a valid place.
        handle::check(unsafe { IsProcessInJob(handle::raw(process), self.raw(), &mut inside) })?;
        Ok(inside != 0)
    }

    fn running(&self) -> io::Result<u32> {
        // SAFETY: zero is a valid value of this plain structure.
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
        let size = size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32;
        // SAFETY: `info` is of the class and size given.
        handle::check(unsafe { QueryInformationJobObject(self.raw(), JobObjectBasicAccountingInformation, (&raw mut info).cast(), size, null_mut()) })?;
        Ok(info.ActiveProcesses)
    }

    fn ids(&self) -> io::Result<Vec<u32>> {
        let mut room = 64;
        loop {
            // Two counts of 32 bits, then one word per process.
            let mut buffer = vec![0usize; 1 + room];
            let size = (buffer.len() * size_of::<usize>()) as u32;
            // SAFETY: the buffer is aligned and of the size given.
            match handle::check(unsafe { QueryInformationJobObject(self.raw(), JobObjectBasicProcessIdList, buffer.as_mut_ptr().cast(), size, null_mut()) }) {
                Err(e) if e.raw_os_error() == Some(ERROR_MORE_DATA as i32) => room *= 4,
                Err(e) => return Err(e),
                Ok(()) => {
                    let list = buffer.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
                    // SAFETY: the call filled the count and that many identifiers after it.
                    let ids = unsafe { std::slice::from_raw_parts((&raw const (*list).ProcessIdList).cast::<usize>(), (*list).NumberOfProcessIdsInList as usize) };
                    return Ok(ids.iter().map(|id| *id as u32).collect());
                }
            }
        }
    }

    /// Handles on the processes now in the job: the job stops counting one before it has finished ending.
    pub fn members(&self) -> Vec<OwnedHandle> {
        let ids = self.ids().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "cannot list the processes of a session");
            Vec::new()
        });
        // SAFETY: no pointer is passed; a process already gone gives no handle.
        ids.into_iter().filter_map(|id| handle::owned(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, id) }).ok()).collect()
    }

    /// Whether no process was left in the job before `limit` passed.
    pub fn wait_empty(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if self.running().is_ok_and(|n| n == 0) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(POLL);
        }
    }

    /// Waits until each of `members` has ended, for `limit` in all.
    pub fn wait_ended(members: &[OwnedHandle], limit: Duration) {
        let deadline = Instant::now() + limit;
        for process in members {
            let left = deadline.saturating_duration_since(Instant::now());
            // SAFETY: the handle is open with the right to wait on it.
            unsafe { WaitForSingleObject(handle::raw(process), left.as_millis() as u32) };
        }
    }

    pub fn terminate(&self) -> io::Result<()> {
        // SAFETY: the handle is open.
        handle::check(unsafe { TerminateJobObject(self.raw(), 1) })
    }
}
