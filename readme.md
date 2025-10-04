# Rust Resampler Integration Template

This repository is a **template for Rust projects with multiple integration targets**. It demonstrates how to structure a Rust workspace with a reusable **core algorithm crate** and multiple wrappers for different integration needs:
* A command-line executable for testing and scripting
* A C-compatible shared library (`.so`/`.dll`/`.dylib`)
* A Python extension module using [PyO3](https://pyo3.rs/) and [Maturin](https://github.com/PyO3/maturin)
* A custom TCP server that accepts client connections, receives audio data, resamples it, and returns the result
* An RTP transport crate for interoperability with real-time media protocols
* A gRPC streaming API crate with protobuf schema
* A ZeroMQ transport crate using protobuf for serialization

For demonstration purposes, this template performs a simple **audio resampling** task: given a current sample rate, 
a target sample rate and input audio buffers, it produces resampled audio buffers. Users of this template can 
simply substitute `resampler` everywhere for a project-specific prefix.

## 📦 Workspace Layout
```yaml
rust-resampler-template/  
├── Cargo.toml          # Workspace definition  
├── resampler-core/     # Pure Rust library crate with the resampling algorithm  
├── resampler-cli/      # Command-line executable  
├── resampler-ffi/      # C-compatible shared library  
├── resampler-py/       # Python extension module (PyO3 + Maturin)  
├── resampler-tcp/      # Minimal custom TCP server  
├── resampler-rtp/      # RTP transport of setup/data messages and audio buffers  
├── resampler-grpc/     # gRPC streaming API (Protocol Buffers schema)  
└── resampler-zmq/      # ZeroMQ transport with ProtoBuf serialization  
```

## 🚀 Getting Started (terminal)

### 1. Setup Python environment
<!-- TODO: Complete after writing examples for all targets -->
#### Windows
* Install [ffmpeg](https://www.gyan.dev/ffmpeg/builds/#release-builds) and its `bin` folder to your system path
* From a terminal in your project root:
  ```bash
  python3 -m venv .venv
  .venv\Scripts\activate.bat
  pip install -r requirements.txt
  ```

#### Linux
```bash
sudo apt install ffmpeg
python3 -m venv .venv
source .venv/bin/activate
pip install -r requirements.txt
```

### 2. Build crates and integration targets
```bash
cargo build --release --workspace
```

### 3. Run tests
```bash
cargo test --package resampler-core --lib -- tests --show-output
```

## 🚀 Getting Started (VSCode)

### 1. Setup Python environment
* From the command palette (<kbd>Ctrl+Shift+P</kbd>), select `Python: Create Environment...`
* Select a `venv` environment, and name it `.venv`
* Open the integrated terminal (<kbd>Ctrl+`</kbd>)
* Activate the environment and install dependencies using the commands in the previous section

### 2. Build crates and integration targets
* **Terminal** > **Run Build Task...** (<kbd>Ctrl+Shift+B</kbd>)
* Select the crate to build from the menu
* To install the PyO3 crate in the virtual environment, select one of the Maturin build options

### 3. Test crates and integration targets
* Select a target under **Run and Debug** (<kbd>Ctrl+Shift+D</kbd>)
* Run the target (<kbd>F5</kbd>)
* To test the crate directly, open [resampler-core/src/lib.rs](./resampler-core/src/lib.rs) and click on the **Run Tests** CodeLens above the `Tests` module

## 🔌 Integration Targets

### 1. Command-line interface (CLI)
```bash
cargo run -p resampler-cli -- --in-rate 44100 --out-rate 48000 input.wav output.wav
```

### 2. Shared library (FFI)
Example usage from Python via `ctypes`:
```python
import ctypes
import numpy as np

lib = ctypes.CDLL("target/release/libresampler_ffi.so")  # or .dll / .dylib

# Setup function: int resampler_setup(int in_rate, int out_rate, char** reason)
lib.resampler_setup.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.POINTER(ctypes.c_char_p)]
lib.resampler_setup.restype = ctypes.c_int

# Process function: int resampler_process(const float* in_buf, int in_len,
#                                         float* out_buf, int out_capacity,
#                                         int* out_len, char** reason)
lib.resampler_process.argtypes = [
    ctypes.POINTER(ctypes.c_float), ctypes.c_int,
    ctypes.POINTER(ctypes.c_float), ctypes.c_int,
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_char_p)
]
lib.resampler_process.restype = ctypes.c_int

# Example usage
reason = ctypes.c_char_p()
if lib.resampler_setup(44100, 48000, ctypes.byref(reason)) != 0:
    raise RuntimeError("Setup failed: " + reason.value.decode())

# Pretend we loaded raw float32 PCM samples into a NumPy array
input_samples = np.random.randn(1024).astype(np.float32)

out_capacity = 2048
out_buf = (ctypes.c_float * out_capacity)()
out_len = ctypes.c_int()
reason = ctypes.c_char_p()

res = lib.resampler_process(
    input_samples.ctypes.data_as(ctypes.POINTER(ctypes.c_float)), len(input_samples),
    out_buf, out_capacity, ctypes.byref(out_len), ctypes.byref(reason)
)

if res == 0:
    result = np.frombuffer(out_buf, dtype=np.float32, count=out_len.value)
    print("Got", len(result), "resampled samples")
else:
    print("Error:", reason.value.decode())
```
### 3. Python extension module (PyO3 + Maturin)

Build and install locally:
```bash
cd resampler-py
maturin develop
```
Then in Python:
```python
import resampler_py
import numpy as np

# Setup once
ok, reason = resampler_py.setup(44100, 48000)
if not ok:
    raise RuntimeError("Setup failed: " + reason)

# Process buffers
input_samples = np.random.randn(1024).astype(np.float32)
output_samples, reason = resampler_py.process(input_samples)
print("Got", len(output_samples), "resampled samples")
```

### 4. Custom TCP server
```bash
cargo run -p resampler-tcp -- --port 4000
```

Example Python client:
```python
import socket
import struct
import numpy as np

def send_message(sock, tag: bytes, payload: bytes):
    header = struct.pack("!I", len(tag) + len(payload))
    sock.sendall(header + tag + payload)

def recv_message(sock):
    (length,) = struct.unpack("!I", sock.recv(4))
    data = sock.recv(length)
    return data

with socket.create_connection(("127.0.0.1", 4000)) as s:
    # Setup message: "SETUP" + in_rate + out_rate
    payload = struct.pack("!II", 44100, 48000)
    send_message(s, b"SETUP", payload)
    response = recv_message(s)
    print("Setup response:", response)

    # Process message: "DATA" + raw float32 samples
    samples = np.random.randn(1024).astype(np.float32).tobytes()
    send_message(s, b"DATA", samples)
    resampled_bytes = recv_message(s)

    output = np.frombuffer(resampled_bytes, dtype=np.float32)
    print("Got", len(output), "resampled samples")
```

This example uses a **simple framing protocol**: each message is prefixed with a 4-byte big-endian length, followed by a tag (`SETUP` or `DATA`) and payload.
The server responds with a success/failure message for setup and raw resampled PCM for data.

### 5. RTP transport
The `resampler-rtp` crate demonstrates interoperability with real-time media protocols.
It wraps the setup and process steps into RTP/RTCP flows:

* **SETUP**: control packet with in/out rates
* **DATA**: PCM float32 samples carried as RTP payloads

Example (client outline in Rust):
```rust
let mut session = resampler_rtp::connect("127.0.0.1:5004")?;
session.setup(44100, 48000)?;
session.send_buffer(&input_samples)?;
let output = session.recv_buffer()?;
```

### 6. gRPC streaming API
The `resampler-grpc` crate defines a Protocol Buffers schema:
```proto
message SetupRequest { int32 in_rate = 1; int32 out_rate = 2; }
message SetupResponse { bool success = 1; string reason = 2; }
message DataRequest { repeated float samples = 1; }
message DataResponse { repeated float resampled = 1; string reason = 2; }

service Resampler {
  rpc Setup(SetupRequest) returns (SetupResponse);
  rpc Process(stream DataRequest) returns (stream DataResponse);
}
```

Example (Python client using `grpcio`):

```python
import grpc
import resampler_pb2, resampler_pb2_grpc

channel = grpc.insecure_channel("localhost:50051")
stub = resampler_pb2_grpc.ResamplerStub(channel)

resp = stub.Setup(resampler_pb2.SetupRequest(in_rate=44100, out_rate=48000))
if not resp.success:
    raise RuntimeError(resp.reason)

for out in stub.Process(iter([resampler_pb2.DataRequest(samples=input_samples)])):
    print("Got", len(out.resampled), "samples")
```

### 7. ZeroMQ transport with ProtoBuf
The `resampler-zmq` crate uses ZeroMQ sockets for flexible messaging, with Protocol Buffers for schema-based serialization (same messages as gRPC).

Example (Python client with `pyzmq` + `protobuf`):
```python
import zmq
import resampler_pb2

ctx = zmq.Context()
sock = ctx.socket(zmq.REQ)
sock.connect("tcp://127.0.0.1:6000")

# Setup
setup = resampler_pb2.SetupRequest(in_rate=44100, out_rate=48000)
sock.send(setup.SerializeToString())
resp = resampler_pb2.SetupResponse.FromString(sock.recv())
if not resp.success:
    raise RuntimeError(resp.reason)

# Process
req = resampler_pb2.DataRequest(samples=input_samples)
sock.send(req.SerializeToString())
resp = resampler_pb2.DataResponse.FromString(sock.recv())
print("Got", len(resp.resampled), "samples")
```

## 🛠️ Dependencies
* [rubato](https://crates.io/crates/rubato) – high-quality Rust audio resampling
* [symphonia](https://crates.io/crates/hound) – Audio I/O
* [hound](https://crates.io/crates/hound) – WAV I/O for examples
* [clap](https://crates.io/crates/clap) – CLI argument parsing
* [pyo3](https://crates.io/crates/pyo3) – Python bindings
* [maturin](https://github.com/PyO3/maturin) – PyO3 build tool
* [rtp](https://crates.io/crates/rtp) – RTP packet support
* [tonic](https://crates.io/crates/tonic) – gRPC in Rust
* [prost](https://crates.io/crates/prost) – Protocol Buffers for gRPC/ZeroMQ
* [zmq](https://crates.io/crates/zmq) – ZeroMQ bindings for Rust

## 📚 Use Cases
This template can be reused for projects where:
* Performance-critical audio DSP algorithms are implemented in Rust
* Multiple integration paths are required: CLI, C API, Python, network transport
* You want a clean separation of core logic and integration code
* Interoperability with real-time audio protocols (RTP, gRPC, ZMQ) is important

## 🧩 Contributing
* The resampler-core crate should remain pure Rust with no integration dependencies
* Wrappers (`resampler-cli`, `resampler-ffi`, `resampler-py`, `resampler-tcp`, `resampler-rtp`, `resampler-grpc`, `resampler-zmq`) are kept minimal and only handle integration concerns
* Pull requests adding new integration layers or extending the example are welcome

## 📜 License
This repository is released under the MIT license. See [LICENSE](./LICENSE) for additional details.
