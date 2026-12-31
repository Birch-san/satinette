# Satinette

<img src="docs/images/raccoon/raccoon.webp" alt="a sleeping raccoon, embroidered in polyneon thread on a high-pile towel" height="200">

<!-- ![sleeping raccoon design, with vectors drawn in an Affinity window on the left, and stitches planned in a Satinette window on the right](docs/images/raccoon/app-side-by-side.png) -->

Embroidery planner for [Affinity](https://www.affinity.studio/), with a live preview of the stitches.

Satinette is an application which sits beside Affinity. It watches the document you have open, and maintains a plan of how to stitch it on your embroidery machine. You can customize how each fill or stroke will be stitched; stitch settings are saved on the objects in the Affinity document. Once ready, you can export a file for your embroidery machine.  
_Embroiderers call this kind of program *digitizing* software. It doesn't connect to the machine or control it._

<img src="docs/images/raccoon/affinity-screenshot.png" alt="sleeping raccoon design, with vectors drawn in an Affinity window" width="43%"><img src="docs/images/raccoon/satinette-screenshot.png" alt="stitches of the sleeping raccoon planned in a Satinette window" width="57%">

<!-- ![Satinette showing a whale: satin border, a wash of two blues, and its settings on the right](docs/images/app.jpg) -->

The stitch engine is a Rust port of the one in [Ink/Stitch](https://inkstitch.org), the free embroidery extension for [Inkscape](https://inkscape.org/). Most of what Satinette knows about sewing comes from there. It isn't made or endorsed by Ink/Stitch, Inkscape, Canva or Affinity. See [credits](CREDITS.md).

## Why it exists

I do my vector drawing in Affinity, and wanted to plan the embroidery there too, instead of exporting an SVG and carrying on in Inkscape.
That workflow didn't work well because there isn't a clear cutoff point where the vector design is finished and all that remains is designate embroidery params. Instead I found myself modifying the vector design further in Inkscape: changing stroke thicknesses, modifying layer order, cutting holes where shapes overlap. Changing shapes after seeing what they looked like in the stitch plan, where I needed more coverage or less overlap. I didn't like how far the vector design diverged in service of influencing the embroidery plan. I didn't like having to keep opening the modal dialogues to see the embroidery preview, then close them to regain control of the canvas.

The application is made for my own projects, and is shaped by the things I do most. I'm sharing it in case you work the same way.

## State of the project

- Most stitch types are [checked against Ink/Stitch's own output](docs/STATUS.md). I've embroidered about 11 items with it at the time of writing (5 towels, 2 handkerchiefs, 4 tests) and everything's come out well, behaving just as reliably as Ink/Stitch did for me, but with a workflow I prefer. I've only tried Janome's format (`JEF`), on my [Janome MC1000](https://www.thesewingstudio.co.uk/products/janome-memory-craft-1000-sewing-and-embroidery-machine). You may find it helpful to test on scrap fabric first for high-stakes projects.
- I run this on a Mac with Apple silicon. The Windows and Intel Mac versions are built automatically, and nobody has tried them yet.
- You could use it without Affinity via the "Open SVG..." button. I have never tried this. It might be a good way to use it on Linux, which I believe has no official Affinity release.
- It is open source, but not open contribution: I don't expect to spend time on issues or pull requests. Feel free to fork it.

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

### Knock-out

I didn't like stacking threads up in big piles (colours on top of each other); I prefer a flatter relief, since seeing big ridges whenever thread colour changes or an outline is used, reminds me of cheap merchandise which lacks subtlety.

The "knock-out" functionality lets you punch a hole in your fill anywhere it's covered by a layer above, so threads don't pile up.  
This is done without changing your illustration in Affinity. Only the stitch plan changes.  
This is provided because in Inkscape I disliked manually cutting holes in my vector design just to influence the embroidery plan.

_Knock-out cuts holes in the red body of the ladybird, where it knows that black fills and strokes will be overlaid on top of it._  
<img src="docs/images/knock-out.jpg" alt="Three stitched ladybird bodies: one solid, one with holes where the spots and wing line go, one finished" height="200px">

Reasons to do this (in my opinion):

- can save thread and reduce the number of stitches in your design (and thus the wait time)
- can reduce how many of your stitches are "needle colliding with a previously-placed stitch", which can make distressing thudding sounds
- should there be any gaps in your topmost layer of stitches: we don't risk showing "a stitch of the wrong colour" beneath it. instead, the fabric below would be what shows through the gap, which can be more subtle.

Reasons not to do this:

- the fill may need extra stitches to go around the holes, for example employing a more circuitous underlay
- fills which follow contours will have to do gymnastics to navigate around the holes, which may make the stitches converge and spiral in more complicated ways which are distracting
- may make a less stable or consistent fill, because the fill navigates around islands instead of bulldozing through them, so the fabric may not get pulled as uniformly as with a full-coverage fill upon which you stack other colours
- risks leaving unfilled gaps (you can mitigate this via knock-out overlap)

You may want to give your document a generous "Knock-out overlap" so that fills still intrude into the occluding shape a bit.

Often it suffices to just knock-out holes where your layer is covered by _fills_, i.e. allow _strokes_ to cover the layer as usual.

### Satin "edge"

I wanted satins to *know* when they're being used as outlines, so that they can cooperate with the fill to negotiate a feathered edge.  
So, "satin edge" is a property you can give to a _fill_, to define its own satin outline purely in embroidery parameters (not utilizing a stroke in the vector design).

There are two ways to ask for this:

1-layer (i.e. a stroked fill)  
<img src="docs/images/satin-edge.jpg" alt="Two stitched leaves with a dark border: one with a clean line between border and fill, one where the border's stitches reach into the fill" height="200px">

<table>
  <thead>
    <tr>
      <th></th>
      <td>Left Image</td>
      <td>Right Image</td>
    </tr>
  </thead>
  <tbody>
    <tr>
      <th>Fill</th>
      <td>Tatami Stitch</td>
      <td>Tatami Stitch with Satin Edge</td>
    </tr>
    <tr>
      <th>Stroke</th>
      <td>Satin Column</td>
      <td>—</td>
    </tr>
  </tbody>
</table>

With separate fill and stroke: the satin column is independent and doesn't know about the fill stitch.  

With a satin edged fill: the satin is provided as a property of the fill stitch itself. It sources the _colour_ from the stroke, but "how the satin is stitched" is a property of the fill, and allows the fill to cooperate with the stroke to feather the inside edge of the satin.

You may notice that the "satin edge" is inset a bit compared to where a dedicated satin column would be. If you want it to be placed where the fill's _stroke_ would be, then enable "Edge centered on the outline".

The satin edge has its own set of properties for configuring pull compensation and underlays, just like a dedicated satin column would.

2-layer (i.e. stroke and fill in separate layers)  
<img src="docs/images/join-the-fill-below.jpg" alt="Two stitched leaves with a dark line along the lower edge only: one plain, one whose stitches reach into the fill" height="200px">

<table>
  <thead>
    <tr>
      <th></th>
      <td>Left Image</td>
      <td>Right Image</td>
    </tr>
  </thead>
  <tbody>
    <tr>
      <th>Stroke properties</th>
      <td>—</td>
      <td>Join the Fill Below</td>
    </tr>
  </tbody>
</table>

Use this when you want a satin to cooperate with a fill but it's not possible for you to simply stroke the fill, e.g. because you don't wish to stroke its whole perimeter.

### Satin fills
The two "rails" between which the satin stitches alternate, are located for you.  
Click to add rungs, which set the direction of the stitches, and drag them to adjust. They are stored with the object, not drawn in the document.

![A crescent moon in satin, with draggable rungs across it](docs/images/satin-from-shape.png)

### Pooled edge
A fill in two threads that imitates watercolour. It can source its light and dark from a raster image placed in another layer.  
Satin strokes can try to match the colour of the nearby fill.

![A painted blue whale, and the same whale in stitches](docs/images/watercolour.jpg)

Alternatively (i.e. if you don't have a watercolour image to sample from): it can be told to follow the contours of the vector shape, gathering darker thread towards edges, like pigment dragged to the edge by a brush.

### Relief
A fill whose rows curve to follow a [depth map](docs/depth-maps.md), so that light catches the thread as if the shape were
rounded. Left, straight rows; right, relief:

![Two stitched bears: flat rows, and rows curving round the cheeks and ears](docs/images/relief.jpg)

### Explanations
Select an object to read how it is stitched and why. Point at a jump, trim or colour change to see what caused it.

### The rest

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
