# Making depth maps for relief fills

A *relief* fill needs a depth map: a grey picture in which nearer parts are brighter. It can come from a photo of a toy or a
person, from a 3D program, or from your own brush.

## Using one

1. In Affinity, place the depth map over your artwork, lined up with it. Give the layer a name with "depth" in it. You can hide the
   layer.
2. Select the filled shape, and choose the fill method *Relief (from a depth image)*.
3. Look at it in the *Realistic* view. If the rows wander, raise *Smoothing*; if you then lose a limb or a cheek, tick *Keep depth
   edges*.
4. If eyes or a mouth dent the rows around them, tick *Ignore the depth under objects on top*.

[features.md](features.md) describes every setting. `docs/examples/bear.svg` has one to try.

## Painting one

For a simple character, soft airbrushed white blobs on black do well: brightest where the form comes nearest, fading towards the
edges. Smooth matters more than accurate.

## From a photo

A *depth estimator* works out depth from an ordinary photo. Any that gives a grey picture with near parts bright will do;
if yours is the other way round, invert it.

I use [Depth Anything 3](https://github.com/ByteDance-Seed/depth-anything-3), through the script
[`tools/depth-map.py`](../tools/depth-map.py). This takes some comfort with a terminal, Python 3.12, and a few gigabytes of disk:

```sh
git clone https://github.com/ByteDance-Seed/depth-anything-3
python3.12 -m venv depth-venv
depth-venv/bin/pip install torch torchvision numpy pillow einops omegaconf addict huggingface_hub safetensors opencv-python-headless imageio
PYTHONPATH=depth-anything-3/src depth-venv/bin/python tools/depth-map.py photo.jpg photo-depth.png
```

The first run downloads the model. Your photo stays on your computer.

**Check the model's licence.** The script's default, `DA3-LARGE-1.1`, is the one I have used; its licence (CC BY-NC 4.0) doesn't
allow commercial use. If you sell your work, use one that does: `--model depth-anything/DA3MONO-LARGE` is under Apache 2.0, though I
haven't tried it.

Tips: use an evenly lit photo, taken from the front, with the subject filling most of it. Shiny parts can come out as holes; paint over them in
the depth map.
