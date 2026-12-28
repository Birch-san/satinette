#!/usr/bin/env python3
"""Make a depth map (nearer = brighter) from a photo, for relief fills. See docs/depth-maps.md for setting up.

    depth-map.py PHOTO OUT.png [--model depth-anything/DA3-LARGE-1.1] [--resolution 1008]

Uses Depth Anything 3 (https://github.com/ByteDance-Seed/depth-anything-3), which must be on PYTHONPATH.
"""
import argparse
import sys
import types

import numpy as np
import torch
from PIL import Image


def stub(name, **functions):
    """Stand in for a part of Depth Anything 3 that one picture never uses, so its dependencies need not be installed."""
    module = types.ModuleType(name)
    for k, v in functions.items():
        setattr(module, k, v)
    sys.modules[name] = module


stub("depth_anything_3.utils.export", export=lambda *a, **k: None)  # video, meshes, point clouds
stub("depth_anything_3.utils.pose_align", align_poses_umeyama=lambda *a, **k: None)  # several views
if not hasattr(torch.jit, "script"):  # gone from recent PyTorch; used only to run faster
    torch.jit.script = lambda fn=None, *a, **k: fn
from depth_anything_3.api import DepthAnything3  # noqa: E402

args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
args.add_argument("photo")
args.add_argument("out")
args.add_argument("--model", default="depth-anything/DA3-LARGE-1.1")
args.add_argument("--resolution", type=int, default=1008)
args = args.parse_args()

device = "cuda" if torch.cuda.is_available() else "mps" if torch.backends.mps.is_available() else "cpu"
model = DepthAnything3.from_pretrained(args.model).to(device=torch.device(device)).eval()
photo = Image.open(args.photo).convert("RGB")
with torch.no_grad():
    depth = model.inference([photo], process_res=args.resolution).depth[0].astype(np.float32)
depth = np.array(Image.fromarray(depth).resize(photo.size, Image.BICUBIC))
far, near = np.percentile(depth, 99.5), np.percentile(depth, 0.5)
Image.fromarray((np.clip((far - depth) / max(far - near, 1e-6), 0, 1) * 65535).astype(np.uint16)).save(args.out)
print(f"wrote {args.out} ({photo.width} x {photo.height}, on {device})")
