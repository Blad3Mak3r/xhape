# The model that finds people

`person.onnx` is the MobileNetV3 model of [RobustVideoMatting](https://github.com/PeterL1n/RobustVideoMatting) v1.0.0
(`rvm_mobilenetv3_fp16.onnx`, GPL-3.0, by Shanchuan Lin, Linjie Yang, Imran Saleemi and Soumyadip Sengupta), changed by
`make.py`: it only answers how much of each pixel is a person, takes a picture already made small, has named sizes, and
works around a fault of ONNX Runtime's WebGPU provider. To make it again:

```bash
pip install onnx onnxsim numpy
curl -LO https://github.com/PeterL1n/RobustVideoMatting/releases/download/v1.0.0/rvm_mobilenetv3_fp16.onnx
python make.py rvm_mobilenetv3_fp16.onnx person.onnx
```

## The libraries that run it

`scripts/fetch-cutout.ps1` and `fetch-cutout.sh` download ONNX Runtime 1.28.0 and its WebGPU provider 0.4.0. Before
raising a version, look for a telemetry uploader in the new files (the text `data.microsoft.com`). On Linux ONNX Runtime
has one from 1.29 and the provider already in 0.4.0; on Windows the provider has one from 0.5. `turn_telemetry_off` sets
the variable that disables it, and `engine.rs` does not start without it.
