"""Makes the model Xhape carries, person.onnx, from RobustVideoMatting's rvm_mobilenetv3_fp16.onnx."""
import sys
import numpy as np, onnx, onnxsim
from onnx import TensorProto as T, helper as H, numpy_helper as nh

source, target = sys.argv[1:3]
model = onnx.load(source)
graph = model.graph
# Xhape gives it the picture already small, so the model never shrinks it itself.
graph.initializer.append(nh.from_array(np.array([1], np.float32), "downsample_ratio"))
graph.input.remove(next(i for i in graph.input if i.name == "downsample_ratio"))
graph.output.remove(next(o for o in graph.output if o.name == "fgr"))
model, ok = onnxsim.simplify(model)
assert ok
graph = model.graph
weights = {i.name: i for i in graph.initializer}
nodes = [H.make_node("Cast", ["src"], ["src16"], to=T.FLOAT16)]
for node in graph.node:
    for names in (node.input, node.output):
        for i, name in enumerate(names):
            if name == "src":
                names[i] = "src16"
            elif name == "pha":
                names[i] = "pha16"
    group = next((a.i for a in node.attribute if a.name == "group"), 1)
    if node.op_type == "Conv" and group == 1:
        kernel = nh.to_array(weights[node.input[1]])
        short = -kernel.shape[1] % 4
        # ONNX Runtime's WebGPU provider computes 3x3 convolutions of some odd channel counts (171)
        # wrongly: channels of zeros round them up to a multiple of four.
        if kernel.shape[2] > 1 and short:
            out = node.output[0]
            pads = nh.from_array(np.array([0, 0, 0, 0, 0, short, 0, 0], np.int64), out + "_pads")
            zeros = np.zeros((kernel.shape[0], short, *kernel.shape[2:]), kernel.dtype)
            graph.initializer.extend([pads, nh.from_array(np.concatenate([kernel, zeros], 1), out + "_kernel")])
            nodes.append(H.make_node("Pad", [node.input[0], out + "_pads"], [out + "_padded"]))
            node.input[0], node.input[1] = out + "_padded", out + "_kernel"
    nodes.append(node)
nodes.append(H.make_node("Cast", ["pha16"], ["pha"], to=T.FLOAT))
del graph.node[:], graph.value_info[:]
graph.node.extend(nodes)
used = {name for node in graph.node for name in node.input}
kept = [i for i in graph.initializer if i.name in used]
del graph.initializer[:]
graph.initializer.extend(kept)
# Named sizes, which the session sets: each state is half the one before.
io = {"src": (T.FLOAT, 3, "0"), "pha": (T.FLOAT, 1, "0")}
io |= {f"r{i}{way}": (T.FLOAT16, channels, str(i)) for i, channels in enumerate((16, 20, 40, 64), 1) for way in "io"}
for value in [*graph.input, *graph.output]:
    kind, channels, level = io[value.name]
    value.CopyFrom(H.make_tensor_value_info(value.name, kind, [1, channels, "h" + level, "w" + level]))
onnx.save(model, target)
