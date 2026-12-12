# Wortschatz-Tabelle des SigLIP-2-Textmodells auf 8 Bit (Maßstab je Wort) verkleinern.
#   python shrink_text.py <text_model_q4f16.onnx> <text.onnx>
# Ersetzt nur den Gather auf token_embedding (fp16, 256000 x 768 = 393 MB) durch
# int8-Tabelle + Maßstab je Wort (197 MB). Alles andere bleibt unverändert.
# Nur Standard-Operatoren (Gather, Cast, Mul), damit jede ONNX Runtime es rechnen kann.
# Geprüft (tools/clip-model/README.md): 97–98 % gleiche Treffer wie vorher.
import sys
import numpy as np
import onnx
from onnx import helper as h, numpy_helper as nh, TensorProto as T

src, dst = sys.argv[1], sys.argv[2]
m = onnx.load(src)
g = m.graph
emb_name = 'text_model.embeddings.token_embedding.weight'
init = next(t for t in g.initializer if t.name == emb_name)
W = nh.to_array(init).astype(np.float32)
gather = next(n for n in g.node if n.op_type == 'Gather' and n.input[0] == emb_name)
users = [n for n in g.node if emb_name in n.input]
assert len(users) == 1, 'Wortschatz-Tabelle wird mehrfach verwendet'
ids, out, out_dtype = gather.input[1], gather.output[0], init.data_type
g.initializer.remove(init)

s = np.abs(W).max(axis=1, keepdims=True) / 127.0
s[s == 0] = 1
q = np.clip(np.round(W / s), -127, 127).astype(np.int8)
P = 'emb_q/'
nodes = [
    h.make_node('Gather', [P + 'w', ids], [P + 'gw']),
    h.make_node('Gather', [P + 's', ids], [P + 'gs']),
    h.make_node('Cast', [P + 'gw'], [P + 'fw'], to=T.FLOAT),
    h.make_node('Cast', [P + 'gs'], [P + 'fs'], to=T.FLOAT),
    h.make_node('Mul', [P + 'fw', P + 'fs'], [P + 'y']),
    h.make_node('Cast', [P + 'y'], [out], to=out_dtype),
]
idx = list(g.node).index(gather)
g.node.remove(gather)
for i, n in enumerate(nodes):
    g.node.insert(idx + i, n)
g.initializer.extend([nh.from_array(q, P + 'w'), nh.from_array(s.astype(np.float16), P + 's')])
onnx.checker.check_model(m)
onnx.save(m, dst)
deq = q.astype(np.float32) * s
cos = (deq * W).sum(1) / (np.linalg.norm(deq, axis=1) * np.linalg.norm(W, axis=1) + 1e-9)
print(f'Wortschatz 8 Bit: Kosinus je Wort min {cos.min():.4f}, mittel {cos.mean():.5f}')
