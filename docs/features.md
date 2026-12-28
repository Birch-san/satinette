# Features and settings

The [README](../README.md) is the short version. Features listed under **Satinette's own** are not in Ink/Stitch;
the rest work, and stitch, as they do there. Ink/Stitch's own [documentation](https://inkstitch.org/docs/) explains its
parameters in depth, and applies here too.

**Satinette's own:** satin from a filled shape, rungs without drawing them, knock-out, automatic order, pooled edge, density from an
image, two threads from the fill, satin edge, relief fill, dashed satin, rings that start right there, join the fill below,
pressure, stroke alignment, live auto-route, underlay-first lettering, appliqué in one step, basting, trimming of long jumps, the
realistic view, and explanations of how each object is stitched.

- **Select** objects in Affinity, in the app's list, or by clicking their stitches in the preview.
- **Parameters** on the right are Ink/Stitch's, grouped by stitch type. Changes show in the preview at once and are
  saved on the object in Affinity.
- **How this is stitched** says what the app made of the object and why: for example, that a stroke marked as satin is
  too thin and is sewn as a running stitch, or how a satin's rails and rungs were found. It also warns when a fill's rows
  are no further apart than the minimum stitch length: the short step between rows is then dropped, and the rows pair up
  in Vs at the edges, leaving gaps. Keep the minimum stitch length below the row spacing (0.25 mm by default).
- **Warped objects**: Affinity does not let plug-ins read a warp group's warp, so an object inside one is sewn unwarped and
  marked (!). To sew the warped shape, duplicate the group, convert the copy to curves (Layer ▸ Convert to Curves), hide
  the original, and check the copy's stitch settings.
- **Satin from a filled shape**: select a filled object and choose *Fill: Satin*. The outline is split into two rails at
  ends A and B, found automatically (a triangle's apex and base, an oval's tips). Drag the A/B squares along the outline
  to move the ends; Alt-drag a square to widen a point end into a flat end. *Reverse* swaps the direction.
- **Rungs without drawing them**: with a satin selected, *Add rung* and click where the stitches should run straight
  across. Drag a rung's dots along the rails; right-click a dot to delete it. Rungs are stored on the object, not drawn.
- **Stitch order**: *Earlier* / *Later* change the order objects are sewn in, without touching Affinity's layers. *Automatic* picks an
  order with fewer colour changes and jumps (objects that overlap keep their stacking order), and keeps your layer order when
  nothing better is found.
- **Knock-out**: where an object covers part of a fill below it (a pupil on the white of an eye), that part of the fill is left out,
  with a small overlap so no gap shows. Your artwork is not changed. On by default for Affinity documents (Design settings);
  per object, *Cut holes where covered* / *Cut holes below* switch it off. *Cut holes where covered by fills only* cuts a
  fill only where fills above cover it (a cheek on a face), leaving it under satins and lines, which stack well.
- **Pooled edge (watercolour)**: a fill method of Satinette's own. The shape is filled with rings that follow its outline, every ring
  sewn once, in one of two colours: the object's fill colour and a *rim colour* (usually the darker). The rim colour gathers
  at the edge, like pigment pooling where a wash dries, and is also mixed thinly through the middle in blotches and more
  towards the bottom, where pigment settles, so the middle is not flat. Settings: rim colour, rim width, softness (how far
  the edge fades in), blotchiness and blotch size, wash in the middle, mottling, and settling. The rim colour is sewn first
  (with the underlay) and travels under the fill colour, so there are no jumps and one colour change. Holes that knock-out
  cuts (eyes, say) get no rim of their own unless you tick *Rim around cut-out holes*. Click **Real thread**
  below the preview to judge the look.
- **Density from an image** (pooled edge): tick it to take the rim colour's share from a painting placed under the shape
  (such as a hidden image layer in Affinity, or an `<image>` in an SVG) instead of the edge and wash settings. The paper
  colour is measured just outside the shape and divided out; the pigment is the image's dominant colour inside it, and
  pixels of other colours (eyes, cheeks) or bare paper (where the painting and the outline do not quite meet) are filled in
  from around them. Each point gets the share of rim thread whose mix with the fill thread looks like the painting there;
  *Image detail*, *Image contrast* and *Image lightness* adjust it, and *Allow for overlap* adds rim thread where the fill
  thread, sewn on top, would hide it. "How this is stitched" shows the paper and pigment found and the range of shares.
  *Ignore the image under objects on top* leaves out the painting wherever an object sewn after the fill lies over it
  (veins you stitch as running or bean stitch, a body), plus *Ignore around them* (0.5 mm), and fills those spots from the
  painting around them, so painted lines you stitch separately do not also darken the fill. Objects that follow the
  outline, such as a border, still let the painting's pooled edge under them be read.
- **Leave the centre unsewn** (pooled edge, a prototype): sew only the rim colour and let the fabric show where the fill
  colour would be, like paper through a thin wash. With density from an image, the painting's paper stands for the fabric.
  *Faintest* (30%) is the least thread sewn: rows spread further apart read as separate lines rather than a paler tone,
  so anything lighter is held at it, and below half of it the fabric is left bare. The outline is always sewn. There is no
  underlay; travel keeps to rows already sewn, and the thread is cut wherever it would otherwise cross bare fabric. Meant
  for flat fabric: on a towel the pile rises between the rows. Faint areas look more like line drawing than wash.
- **Two threads from the fill** (satin): a satin border around an image-led pooled-edge fill can share its two threads. Each
  V of the satin (across and back) takes the thread the fill is actually sewn in just inside the satin's inner edge (at least
  1 mm inside the outline; the painting if the fill is not sewn first), so the border agrees with the fill next to it. Where the fill shows less than 15% of a thread, the border uses only
  the other (*Use one thread where the other is under*); *Least of each thread* (0%) keeps a share of both instead, and
  *Shortest stretch of one thread* (0 mm: V by V) changes threads in stretches. The light V's are sewn first, with the
  underlay, travelling down the middle of the satin where the dark V's cover it; the dark V's follow, running along the
  outer edge across short gaps and cutting the thread across longer ones (*Cut the top thread across gaps over*, 2 mm).
- **Satin edge** (any fill, *Satin edge* group), for a fill and stroke on one layer: a tidy satin outside that blends into the fill inside. The satin lies
  just inside the outline (it never grows the shape), or, with *Edge centred on the outline*, exactly where a stroke of
  that width would be (or outside or inside, if the shape has a stroke aligned so), in the stroke's colour and width (the stroke is not sewn on its own);
  its inner ends stop at varied depths (*Feather*, 50% of the width), and the fill stops under the shortest of them
  (*Fill reaches under by*, 0.2 mm), so the two interlock instead of piling up into a ridge. *Long and short* alternates
  the inner ends (full width, then shortened by Feather) as in long-and-short stitch, instead of varying them at random. Holes get an edge too. Around an
  image-led pooled-edge fill it uses the fill's two threads.
- **Relief fill** (fill method *Relief (from a depth image)*): rows that wrap round a form instead of running straight,
  so a head reads as a dome and limbs as rounded, by the way the thread catches the light. It reads a depth map
  placed over the artwork as an image layer (greyscale, nearer is brighter; hidden is fine), such as one made from a
  reference photo with a depth estimator (Depth Anything, Depth Pro). The layer is the one named in *Depth image layer*,
  or else one with "depth" in its name. The rows follow lines of equal depth but stay evenly spaced; the rings round
  each top are sewn as a double spiral, so no seam shows. *Smoothing* (1.5 mm) keeps the rows from following fur and
  texture in the depth. Row spacing, stitch length and stagger are the fill's usual ones; the underlay is the usual
  tatami underlay. Judge it in the *Realistic* view. Expect more and shorter stitches than tatami (curved rows).
  *Ignore the depth under objects on top* leaves out the depth wherever something sewn after the fill lies over it
  (eyes, a mouth, a cheek; borders along the outline do not count), widened by *Ignore around them* (1 mm), and fills
  it in smoothly from the depth all round. Use it when the photo's pile was pressed flat by the doll's own
  linework, so the rows do not dip where your satin lines go.
  *Smoothing* blurs the depth only within the fill's own shape, so the background never blends in at the
  silhouette. *Keep depth edges* smooths only across small differences in depth (an edge-preserving, bilateral
  smoothing, its threshold set from the pile's ripple), so a wide smoothing (5–8 mm) can take out the pile's meander
  and still keep a limb or bump in front of the body; a light plain smoothing follows. Without it, keep the
  smoothing below about a quarter of the smallest form's width (3 mm on a 12 mm wide body).
  For coverage, each stitch on a curved row crosses its curve (straying at most half its sag either side, and no
  further than 0.4 of the row spacing, whatever *Running stitch tolerance* says), and where the rows fan apart to more
  than 1.25 times the spacing, short rows fill in between, each sewn out and back from the row beside it.
- **Dashed satin** (satin lines, *Dashes* group): a satin made from one line sewn as dashes, each a short satin with the
  line's settings (round caps included), joined by a single stitch along the line across each gap, so there are no knots
  or trims. *Dash length* and *Gap* are as seen (caps counted); the gaps stretch a little so the line starts and ends on a
  whole dash. The dashes start from the end nearer the object sewn before. For a dashed *running* line, use a bean stitch
  pattern instead (Line stitch, *Bean stitch number of repeats* `2 2 2 0`).
- **Rings start right there** (satins, under *Start at nearest point*): a closed satin, such as a circle, begins its
  stitches where it is nearest the stitch before it (or at its start point). Ink/Stitch instead starts a ring at its first
  node and reaches it by a running stitch along the middle, which the satin then sews over, padding that stretch of the
  ring. Off by default, as in Ink/Stitch.
- **Join the fill below** (satin lines, *Join the fill below* group), for a fill and a line on two separate layers: the satin
  edge for an outline drawn as its own line along all or part of a fill's edge. The app finds the fill below whose edge the line follows and which side of the satin faces
  it; that side's ends stop at varied depths (*Feather*, *Long and short*), and along the line the fill stops under the
  shortest of them (*Fill reaches under by*, past its own edge if the line is centred on it), so the satin steps down from
  the fill instead of standing on it. Elsewhere the fill keeps its edge; the satin stays where it is drawn. The line's
  whole length gets the varied ends, so end it where the fill ends. A closed line all the way round a fill works too. The line has to be
  above its fill; if the fill it runs along is above it instead, *How this is stitched* says so and it is sewn as usual. Underlay is kept to the part every stitch covers. If the fill has a satin edge of its own, a line round (nearly) all of it
  takes that edge's place; a shorter line, or one on a fill with a stroke of its own, feathers towards the fill, which is sewn as it is.
- **Stroke alignment**: a stroke Affinity aligns inside or outside a closed outline is sewn there, as drawn (SVG has no
  such setting, so SVG files are unchanged). Satins drawn as two rails are left as they are.
- **Tartan** (fill method *Tartan*): a woven check, from Ink/Stitch. The inspector has an editor with a preview of the
  weave: paste a thread count (such as `B/24 W4 B24 R2 K24 G24 W/2`) or start from an example, then set scale, rotation,
  offsets, mirroring and the thinnest stripe worth filling (thinner ones are sewn as lines).
- **Cross stitch** (fill method *Cross stitch*): crosses on a grid, from Ink/Stitch, in every one of its styles (whole,
  half, upright, double, Smyrna). *Pattern size* is one square's size, and squares line up between objects. *How this is
  stitched* says how many crosses there are, and whether parts were too small for one.
- **Pressure**: a line drawn with a pressure curve (Affinity's *Pressure* in the Stroke panel, or a pencil or brush
  stroke drawn with a stylus) and sewn as a satin is as wide as Affinity draws it along its length, never narrower than
  0.2 mm. The satin's width is the stroke's widest point. SVG has no such thing, so SVG files are unchanged.
- **Caps and joins**: a line from Affinity sewn as a satin keeps the stroke's caps. Round caps sew a half circle past
  each end and square caps carry on by half the width; with a pressure curve, each cap is as wide as the satin at that
  end. Corners follow the stroke's join (round, bevel or mitre), as they would from Affinity's SVG export. Ink/Stitch
  sews every line satin with flat ends, so SVG files are unchanged.
- **Lettering**: draw a line where the text should sit, select it and choose *Lettering*. Type the text and pick one of
  Ink/Stitch's embroidery fonts: they are digitized by hand, letter by letter, and are read from your own Ink/Stitch
  installation (hover a font to see it). The text starts at the line's start and runs along it, with the baseline on the
  line (*Centre* centres it on the line's middle, *Right* ends it at the line's end). Size, alignment, trims after each
  line, word or letter, spacing, and sewing every other line backwards work as in Ink/Stitch's lettering dialog, and
  give exactly its stitches. The letters take the line's colour unless you choose the font's colours. The line itself is
  not sewn. The two fonts that ask for Ink/Stitch's auto-satin (Ink/Stitch Small and Medium Font) have their satins
  routed as Ink/Stitch does. Cross-stitch fonts work too: their grid grows with the letters' size and turns with the line. *Underlay first* (Satinette's own) pins the text before its
  satins: each word's underlay (or the whole text's) is sewn first, then the satins back from the last letter, each from
  its other end, so the passes join without a jump; letters the font sews apart get their own pass, so it adds no trims. For a sentence with few jumps, pick a joined-up
  script such as Montecarlo or Monicha: each word sews in one go, so only word gaps, line breaks and the odd i-dot jump.
- **Auto-route**: select satins and choose *Auto-route → Route together*. They are routed as Ink/Stitch's
  *Auto-Route Satin Columns* does: cut where a jump would be long and joined by running stitch hidden under the
  satins, in the order with the shortest jumps (or the layer order), optionally trimming the jumps that remain, from a
  start and to an end you can set. Unlike Ink/Stitch's tool it changes nothing in your drawing: move a satin and the
  route follows. Works with filled-shape satins too.
- **Appliqué**: choose *Fill: Appliqué* for a shape to be cut from fabric. It sews a placement line, stops so you can lay the
  fabric, sews a tack-down, stops so you can trim, then sews a satin cover. *Save cut shapes…* writes the fabric outlines at
  actual size as an SVG to print or cut.
- **Basting** (Design settings): a long running stitch sewn first, as a box or an outline around the design, in the
  thread the design starts with, so it adds no colour change.
  An outline may have a negative distance, which runs it inside the design's edge: at −(half a border satin's
  width + 0.25 mm) it lies under the satin's middle, where it stays in and the design (and hoop) stays the same size.
  *Bridge notches narrower than* runs an outline straight across notches narrower than that (where an arm meets a
  leg), instead of diving into them where high-pile fabric would not follow; it is a morphological closing, so the
  rest of the outline is unchanged but for inside corners rounded off to half that. Where it crosses bare fabric it
  is pulled out afterwards, so set it just wide enough for the notches that worry you (7–10 mm on a small plush).
  *Under each part* runs a line just inside each separate part of the design instead (each island of a design), 1 mm in
  or as far as the distance says, closer where a part is narrow. The stitching covers it, so it never needs cutting out:
  each part's line is locked and the thread trimmed after it, so no jump thread is left in a gap. Parts too thin for a
  line inside their edge, such as letters, get one along their middle instead (1.5 mm stitches, so it follows their
  curves), under the satin; letters that touch, as in a joined-up word, share one line, and dots are left out.
  Untick *Include in basting* on an object to leave it out (text, say, which its own underlay holds when its turn
  comes): every kind of basting is then worked out from the other objects.
- **Start, end and target points**: set them from the inspector and click in the preview.
- **Thread width** (below the preview; *Paths* / *Real thread*) sets how thick thread is drawn: 0.1 mm, Ink/Stitch's default, shows the stitch paths;
  about 0.4 mm is close to real thread and makes fills look solid, as they will when sewn.
- **Trim long jumps** (Design settings): cut the thread before every jump longer than a length you choose (5 mm to
  start with), so you do not have to snip it by hand. Off by default, as in Ink/Stitch, where only objects with *Trim
  after* (or a trim command) are cut. A cut is written to the `.jef` as three zero-length jumps.
- **Realistic** (below the preview, beside *Paths* / *Real thread*): the stitches as 40 weight thread at its real size
  (2 × 135 dtex: about 0.20 mm round, flattened to about 0.32 × 0.12 mm), on a towel-coloured fabric. The thread is two
  twisted plies of fine filaments. Each stitch comes up out of its needle hole, bends over, and is pulled tight over
  whatever was sewn before it, so underlay lifts a satin and crossings stand out. Zoom in, and the part in view is drawn
  again in more detail, down to the filaments.
  *Polyester* (such as Madeira Polyneon) has a bright, direct shine; *Rayon* (viscose, such as Madeira Classic) is
  slightly thinner, less twisted, and has a softer, broader sheen. *Light from* and *Height* move the light; *Fabric* sets
  the fabric's colour. The twist and the sheen are set by eye, and it is not a physical simulation: the fabric doesn't
  pucker, and pile doesn't come through.
- **Trims, stops and colour changes** are marked on the preview; hover a mark, or a jump, to see why it is there.
- **Export…** writes the format picked beside it (see the table in the [README](../README.md)). The hoop shown is the smallest
  one you own that fits; tick yours, and set your machine's speed for the sewing-time estimate, in **My machine…**.

## Thread palettes in Affinity

Colour settings in the app (such as the pooled-edge fill's rim colour) have a **Thread…** button that opens the same
palettes as grids of swatches; the chosen thread's number and name show beside the colour.

[`palettes/Madeira Rayon.ase`](../palettes/) holds Ink/Stitch's Madeira Rayon thread colours (357, named like
"1000 Black"). In Affinity: **Swatches** panel → panel menu → **Import Palette…**. Other Ink/Stitch palettes (in its
`palettes/` folder) convert with `tools/gpl_to_ase.py IN.gpl OUT.ase`; add `--only 1800,1801,…` to keep just the
threads you own.

`palettes/Madeira Polyneon 40 box 8045.ase` and `palettes/Madeira Rayon 40 box 8040.ase` are the 18 colours of
those two clear-box assortments (lists from [AllStitch](https://allstitch.com/products/polyneon-40-18-x-440-yards-clear-box-collection-8045)
and [Hobbyplotter](https://shop.hobbyplotter.de/pi.php/en/Offers-588/clear-box-polyneon.html) for 8045, which agree, and
[AllStitch](https://allstitch.com/products/rayon-40-box-18-spools-x-220-yards-8040) for 8040), in the same order, so
swatch *n* of one box is the matching thread of the other. `palettes/Madeira Rayon 40 box 8040 plus extras.ase` adds
six single Rayon spools (1222, 1118, 1041, 1032, 1366, 1110) after the box's 18. Colours are Ink/Stitch's screen
estimates.

A `.jef` file can only name Janome's own thread colours, so the machine shows the nearest Janome colour for each
Madeira one; the stitching is the same.
