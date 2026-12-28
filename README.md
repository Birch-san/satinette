# Satinette

Plan machine embroidery in [Affinity](https://www.affinity.studio/), with a live preview of the stitches.

Satinette is a window that sits beside Affinity. It reads the document you have open, works out how each shape and line would be
sewn, and redraws the stitches as you edit. Stitch settings are saved on the objects in the Affinity document. When the design is
ready, it writes a file for your embroidery machine. (Embroiderers call this kind of program *digitizing* software. It doesn't
connect to the machine or control it.)

![Satinette showing a whale: satin border, a wash of two blues, and its settings on the right](docs/images/app.jpg)

The stitch engine is a Rust port of the one in [Ink/Stitch](https://inkstitch.org), the free embroidery extension for Inkscape. Most
of what Satinette knows about sewing comes from there. It isn't made or endorsed by Ink/Stitch, Inkscape, Canva or Affinity. See the
[credits](CREDITS.md).

## Why it exists

I do my vector drawing in Affinity, and wanted to plan the embroidery there too, instead of exporting an SVG and carrying on in
Inkscape. The drawing and the stitching affect each other: the order of layers against the order of threads, how far shapes overlap,
what gets left out underneath. It helps to change both in one place and see the result straight away.

I make it for my own projects, and it is shaped by the things I do most. I'm sharing it in case you work the same way.

## State of the project

- Most stitch types are [checked against Ink/Stitch's own output](docs/STATUS.md). Few designs have been sewn from it so far, and
  only in Janome's format (`JEF`). Test on scrap fabric first.
- The Windows version hasn't been tried alongside Affinity. Linux may work for SVG files; Affinity has no official Linux version.
- It is open source, but not open contribution: I don't expect to spend time on issues or pull requests. You're free to fork it.

## Running it

You need a Mac (macOS 11 or later) or a 64-bit Windows PC, and Affinity 3.3 or later. Without Affinity, it can open SVG files.

**1. Download** the `macos` or `windows` file from the [Releases page](https://github.com/Birch-san/satinette/releases), and
double-click it to unpack it. Or [build it yourself](docs/building.md).

**2. Open it.** The app isn't signed with a paid Apple or Microsoft certificate, so there is a warning the first time:

- **Mac:** move the app to Applications and double-click it. When it says it can't be opened, click **Done**. Then open
  **System Settings → Privacy & Security**, scroll down to **Security**, click **Open Anyway**, and enter your password.
- **Windows:** double-click the app. If a blue "Windows protected your PC" box appears, click **More info**, then **Run anyway**.

**3. Let it talk to Affinity.** In Affinity, open **Settings → Model Context Protocol** and turn on **Enable Affinity MCP**. The
other permissions there can stay off. Satinette connects by itself, and shows your document's name at the top left.

**4. Draw.** Filled shapes become fills, and lines become stitching. Click an object to choose how it is sewn, on the right.

**5. Export.** Pick your machine's format at the top right, click **Export…**, and copy the file to your machine as usual.

If something goes wrong, see [Troubleshooting](docs/troubleshooting.md).

## Formats

| Machine | Format |
|---|---|
| Brother, Babylock | `PES` |
| Janome, Elna | `JEF` |
| Tajima, and most commercial machines | `DST` |
| Bernina, Melco | `EXP` |
| Husqvarna Viking, Pfaff | `VP3` |
| Singer | `XXX` |

`DST` and `EXP` files hold no thread colours, only where to change thread, so the app lists the order to load them in. Some machines
read several formats; the manual will say.

## What it does

Satinette has Ink/Stitch's running, bean, zig-zag, ripple and satin stitches, most of its fills, and its lettering. These parts are
its own:

**Knock-out.** Fills leave out what will be covered, so layers don't pile up (eyes on a face, say). The drawing isn't changed.

**Satin edges.** A fill can have a satin border that feathers into it, instead of standing on it as a ridge. *Join the fill below*
does the same for an outline drawn as its own line.

**Satin from a filled shape.** The two sides are found for you. Click to add rungs, which set the direction of the stitches, and drag
them to adjust. They are stored with the object, not drawn in the document.

![A crescent moon in satin, with draggable rungs across it](docs/images/satin-from-shape.png)

**Pooled edge.** A fill in two threads that imitates watercolour. It can take its light and dark from a painting placed under the
shape, or gather the darker thread at the edge, as drying paint does.

![A painted blue whale, and the same whale in stitches](docs/images/watercolour.jpg)

**Relief.** A fill whose rows curve to follow a [depth map](docs/depth-maps.md), so that light catches the thread as if the shape were
rounded. Left, straight rows; right, relief:

![Two stitched bears: flat rows, and rows curving round the cheeks and ears](docs/images/relief.jpg)

**Explanations.** Select an object to read how it is stitched and why. Point at a jump, trim or colour change to see what caused it.

There is also basting, appliqué, dashed satin, pen pressure, automatic stitch order, a realistic view, and thread palettes for
Affinity. The [full list](docs/features.md) covers every feature and setting.

![Hearts in tatami, contour, circular, meander, cross-stitch, tartan and pooled-edge fills, above satin, dashed satin, zig-zag, bean, E-stitch, ripple and running stitch](docs/images/sampler.jpg)

## What it doesn't do

- Read objects warped with Affinity's warp group. Convert a copy to curves first.
- Guided fill, patterns, and other Ink/Stitch features that need guide marks, which Affinity has no place for.
- Include lettering fonts. They are read from Ink/Stitch, if you have it installed.

## More

- [Features and settings](docs/features.md)
- [Making depth maps](docs/depth-maps.md)
- [Troubleshooting](docs/troubleshooting.md)
- [Building it](docs/building.md)
- [How it is made](docs/ARCHITECTURE.md), [what is done](docs/STATUS.md), and [how parts are ported from Ink/Stitch](docs/PORTING.md)
- [The designs in the pictures](docs/examples)

## Licence

GPL-3.0-or-later, as Ink/Stitch is. What you make with it is yours. [CREDITS.md](CREDITS.md) names the projects it is built on.
