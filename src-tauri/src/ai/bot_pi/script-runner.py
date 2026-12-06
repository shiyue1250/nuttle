"""First-party completion receipt and descendant cleanup for an approved script."""
import contextlib
import ctypes
import io
import json
import os
import pathlib
import runpy
import signal
import sys
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parent


def process_group():
    if os.name != "nt":
        os.setsid()
        return lambda: os.killpg(os.getpgrp(), signal.SIGKILL)
    from ctypes import wintypes as w
    class Basic(ctypes.Structure):
        _fields_ = [("process_time", ctypes.c_longlong), ("job_time", ctypes.c_longlong), ("flags", w.DWORD), ("min_ws", ctypes.c_size_t), ("max_ws", ctypes.c_size_t), ("active", w.DWORD), ("affinity", ctypes.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD)]
    class IO(ctypes.Structure):
        _fields_ = [(n, ctypes.c_ulonglong) for n in ("read_ops", "write_ops", "other_ops", "read_bytes", "write_bytes", "other_bytes")]
    class Limits(ctypes.Structure):
        _fields_ = [("basic", Basic), ("io", IO), ("process_mem", ctypes.c_size_t), ("job_mem", ctypes.c_size_t), ("peak_process", ctypes.c_size_t), ("peak_job", ctypes.c_size_t)]
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateJobObjectW.restype = w.HANDLE
    kernel.CreateJobObjectW.argtypes = [ctypes.c_void_p, w.LPCWSTR]
    kernel.SetInformationJobObject.argtypes = [w.HANDLE, ctypes.c_int, ctypes.c_void_p, w.DWORD]
    kernel.AssignProcessToJobObject.argtypes = [w.HANDLE, w.HANDLE]
    kernel.TerminateJobObject.argtypes = [w.HANDLE, w.UINT]
    job = kernel.CreateJobObjectW(None, None)
    limits = Limits()
    limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    if not job or not kernel.SetInformationJobObject(job, 9, ctypes.byref(limits), ctypes.sizeof(limits)) or not kernel.AssignProcessToJobObject(job, w.HANDLE(-1)):
        raise RuntimeError("无法建立脚本进程清理边界，未执行")
    # The OS closes this noninheritable handle on process exit, killing descendants.
    return lambda: kernel.TerminateJobObject(job, 125)


class Output(io.TextIOBase):
    def __init__(self):
        self.text = ""
    def write(self, s):
        self.text += s[:max(0, 16000 - len(self.text))]
        return len(s)
    def flush(self):
        pass


def main():
    out, err, code = Output(), Output(), 0
    try:
        kill = process_group()
        if (ROOT / "stop").exists():
            raise RuntimeError("任务已取消，未执行")
        def watch():
            deadline = time.monotonic() + 60
            while time.monotonic() < deadline and not (ROOT / "stop").exists():
                time.sleep(.1)
            kill()
            os._exit(125)
        threading.Thread(target=watch, daemon=True).start()
        sys.argv = sys.argv[1:]
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            runpy.run_path(sys.argv[0], run_name="__main__")
    except SystemExit as e:
        code = e.code if isinstance(e.code, int) else (0 if e.code is None else 1)
    except BaseException as e:
        code = 1
        err.write(type(e).__name__ + ": " + str(e))
    receipt = {"exit_code": code, "stdout": out.text, "stderr": err.text}
    temp = ROOT / "receipt.tmp"
    temp.write_text(json.dumps(receipt, ensure_ascii=False), encoding="utf-8")
    temp.replace(ROOT / "receipt.json")
    return code


if __name__ == "__main__":
    sys.exit(main())
