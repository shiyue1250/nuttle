//! An owned Windows job closes the entire SDK process tree even if an async future is dropped.
#[cfg(windows)] pub struct Job(isize);
#[cfg(windows)] impl Job {
    pub fn attach(child:&tokio::process::Child)->Result<Self,String>{
        use windows_sys::Win32::{Foundation::CloseHandle,System::JobObjects::*};
        // Owned child handle; fixed-size writable limit structure, no foreign memory access.
        let handle=unsafe{CreateJobObjectW(std::ptr::null(),std::ptr::null())};
        if handle.is_null(){return Err(std::io::Error::last_os_error().to_string())}
        let mut info:JOBOBJECT_EXTENDED_LIMIT_INFORMATION=unsafe{std::mem::zeroed()};
        info.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured=unsafe{SetInformationJobObject(handle,JobObjectExtendedLimitInformation,&info as *const _ as *const _,std::mem::size_of_val(&info) as u32)};
        let process=match child.raw_handle(){Some(p)=>p,None=>{unsafe{CloseHandle(handle)};return Err("Pi进程句柄不可用".into())}};
        if configured==0||unsafe{AssignProcessToJobObject(handle,process as _)}==0{let error=std::io::Error::last_os_error().to_string();unsafe{CloseHandle(handle)};return Err(format!("不能建立Pi进程回收边界：{error}"))}
        Ok(Self(handle as isize))
    }
}
#[cfg(windows)] impl Drop for Job{fn drop(&mut self){unsafe{windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };}}
