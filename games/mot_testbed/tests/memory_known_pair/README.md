# Memory Match: known-pair co-play

On Windows, run from a command prompt with Python 3 and a trusted local
Godot/MiDot executable. Supply the Mot testbed path; the wrapper stages
a disposable copy. The source must already have been imported: only the Godot global script class cache is copied from .godot. It fails before engine launch if it cannot reserve
127.0.0.1:1 exclusively, and never listens on that port.

```powershell
python run.py --engine <absolute-engine-exe> --testbed <absolute-mot-testbed-directory>
```

The wrapper uses a new profile, passes no provider credentials, and prints
a JSON receipt after checking both engine exit and the success marker.
Do not start a Hub or provider for this test. The scripted choice uses
only previously visible cards. It exercises the real game and local
Origin handler, not a provider, model-memory, microphone, or wire test.
