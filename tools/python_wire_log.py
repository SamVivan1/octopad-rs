"""Wire log of the Python app's serial listener on a real pad (M8-07).

Runs the Python app's own `SerialDaemonListener` (PySide6 stubbed out, so it
needs only pyserial) and prints every byte it writes and reads. Compare with
`cargo test -p octopad-core --lib -- --ignored --nocapture hardware_transcript`.
Set OCTOPAD_PY to the Python repository. Close both apps first.
"""
import os, sys, time, threading
PY = os.environ["OCTOPAD_PY"]
sys.path.insert(0, PY)
sys.path.insert(0, os.path.join(PY, "windows-app"))
import types
qt = types.ModuleType("PySide6"); core = types.ModuleType("PySide6.QtCore")
class QObject:
    def __init__(self,*a,**k): pass
class Signal:
    def __init__(self,*a,**k): pass
    def __get__(self,o,t=None): return self
    def connect(self,*a): pass
    def emit(self,*a): pass
core.QObject=QObject; core.Signal=Signal; core.Slot=lambda *a,**k:(lambda f:f)
qt.QtCore=core; sys.modules["PySide6"]=qt; sys.modules["PySide6.QtCore"]=core
import serial
t0 = time.time()
log = []
def note(d, b):
    log.append(f"{time.time()-t0:6.2f} {d} {b!r}")
class Spy(serial.Serial):
    def write(self, data):
        note("TX", data); return super().write(data)
    def readline(self, *a, **k):
        r = super().readline(*a, **k)
        if r: note("RX", r)
        return r
    def read(self, *a, **k):
        r = super().read(*a, **k)
        if r: note("RX", r)
        return r
serial.Serial = Spy
import serial_listener
events = []
l = serial_listener.SerialDaemonListener(on_event_callback=lambda e: events.append(e))
l.start()
time.sleep(9)
note("--", "send PING"); l.send_command("PING")
time.sleep(1)
note("--", "sync_timings"); l.sync_timings()
time.sleep(2)
l.stop()
print("\n".join(log)); print("events:", events)
