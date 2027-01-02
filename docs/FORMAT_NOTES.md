# Altium binary format notes

What `altium-format` relies on, as verified against the files in
`tests/samples/`. Byte offsets are within a record's payload, little-endian.

## Container

Binary Altium files are OLE2 compound documents (Compound File Binary).
Each document type keeps its records in named streams.

Observed in a private corpus file: a header DIFAT with entries past the
declared FAT sector count that do not hold the free marker. Such a file is
read after setting those entries free (`library.difat_repaired`).

## Schematic (`.SchDoc`, `.SchLib`)

**Framing.** A stream is a run of frames. Each frame starts with a `u32`:
the low 24 bits give the payload length and the high byte gives its kind.
Kind 0 is text: `|KEY=VALUE|KEY=VALUE…`, NUL-terminated, Windows-1252,
with a `%UTF8%KEY` entry overriding `KEY`. Kind 1 is a packed binary
record (library pins).

**`|` inside a value.** A raw `|` would end the field, so a value stores it
as byte `0x8E` in the ANSI form and as `¦` (U+00A6) at the same place in the
`%UTF8%` form. Observed in `tests/samples/simple.SchDoc`: pin records carry
`SwapIDPart=<8E>&<8E>` beside `%UTF8%SwapIDPart=¦&¦`, the same `|&|` that
library pads hold length-prefixed (`Simple.PcbLib`, block after the pad
name). Observed in a private corpus file: parameter values whose ANSI form
holds `0x8E`, with no `%UTF8%` form, where a black-box reference read shows
`|`. The reader pairs the ANSI form's `0x8E` and `0xA6` (a real `¦`), in
order, with the `%UTF8%` form's `¦`, and only the ones paired with `0x8E`
become `|`. An ANSI-only value's `0x8E` is read as `|` too, but there it is
ambiguous: a real `Ž` (Windows-1252 `0x8E`) in an older ANSI-only value
cannot be told apart, so such a record is reported (`part.ansi_pipe_assumed`).
Keys, length-prefixed strings and other text are not touched.

**Documents.** Stream `FileHeader`. Frame 0 is the header. The other
frames are records numbered from 0, and a child names its parent with
`OwnerIndex`. `RECORD=` is the type (see `sch::kind`).

**Libraries.** `FileHeader` lists `CompCount` and `LibRef{i}`, and the
font table a document's sheet record holds (`FontIdCount`, `Size<n>`,
`FontName<n>` and the style keys; every sample has one), which the
symbols' texts name by `FontID` (#174). The reader takes every
`LibRef<n>` in one pass and walks only the keys below `CompCount`: each
run of counted components with no key, between keys or past the last, is
one unreadable entry, so the work is bounded by the keys, not by the count
or an index (#177). Each
symbol is a storage named after its library reference (at most 31
characters, `/` not allowed). Longer names are mapped in `SectionKeys`
through `LibRef{i}` and `SectionKey{i}`. The symbol's `Data` stream starts
with its component record, and the children have no `OwnerIndex`.

**Units.** Coordinates are in 10-mil units. `KEY_FRAC` adds 1/100000 of a
unit. Y points up.

**Binary pin** (kind 1, `RECORD` 2):

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | record id (2) |
| 4 | 1 | reserved |
| 5 | 2 | owner part id (i16) |
| 7 | 1 | display mode |
| 8 | 4 | IEEE symbols: inner edge, outer edge, inside, outside |
| 12 | 1+n | description (length-prefixed) |
| … | 1 | formal type (1) |
| … | 1 | electrical type (0 in, 1 I/O, 2 out, 3 OC, 4 passive, 5 HiZ, 6 OE, 7 power) |
| … | 1 | conglomerate (below) |
| … | 2 | length (i16, 10-mil) |
| … | 2+2 | x, y (i16, 10-mil): the body end of the pin |
| … | 4 | colour |
| … | 1+n | name |
| … | 1+n | designator |

The conglomerate byte, which is the same as text `PinConglomerate`:

| Bits | Meaning |
|---|---|
| 0–1 | quarter turns CCW from +X, from the body end toward the electrical end |
| 2 | hidden (no sample exercises this bit) |
| 3 | name shown |
| 4 | designator shown |

The sample notes that ship with the samples confirm the bit-3/bit-4
assignment: clearing bit 4 hides the designator and clearing bit 3 hides
the name.

`PinFrac` (per symbol) holds fractions, `[u8 tag][len-prefixed pin
index][u32 len][zlib]`. Inflated, it gives three `i32` values (x, y,
length) in 1/100000 units.

### Signal harnesses

Observed: the records are in the `Additional` stream of a `.SchDoc`, framed
like `FileHeader`, header frame first. The tests use synthetic records.

**Owners.** The records of `Additional` are numbered from 0 on their own.
`OwnerIndexAdditionalList=T` says that `OwnerIndex` counts in that list, and
`OwnerIndex` is left out when it is 0.

| `RECORD` | Object | Keys |
|---|---|---|
| 215 | connector | `Location` (top left), `XSize`, `YSize`, `HarnessConnectorSide`, `PrimaryConnectionPosition` |
| 216 | entry, owned by a 215 | `Name`, `DistanceFromTop`, `DistanceFromTop_Frac1` |
| 217 | type text, owned by a 215 | `Text` |
| 218 | harness line | `LocationCount`, `X1`, `Y1`, … as on a wire |

- `DistanceFromTop` counts 100-mil steps, on sheet entries too.
  `DistanceFromTop_Frac1` adds 1/10000 mil (`500000` is 50 mil). The entries
  are not always stored from top to bottom.
- `PrimaryConnectionPosition` is in 10-mil units from the top edge.
- `HarnessConnectorSide` is the side the harness leaves at, and the entries
  are on the opposite one. Observed: 1 (right). Not observed: 0 left, 2 top
  and 3 bottom, which follow the sheet-entry numbering.
- A port that carries a harness has `HarnessType`. The same key is read on
  sheet entries and on 216, where it has not been observed.
- Record 225, a blanket, also occurs in `Additional` ("Notes, parameter
  sets and blankets" below).

A `<sheet>.Harness` file beside the sheet holds its types, one
`TYPE=ENTRY1,ENTRY2` per line.

### Notes, parameter sets and blankets

From the clean-side spec of #78, graded there: **H** known and seen in the
test corpus, **M** known and not seen, **L** inferred. Coordinates are
whole 10-mil units with an optional `_Frac` of 1/100000 unit, Y up; colours
are BGR integers (`255` is red), black when absent.

**Note (209).** The text frame's keys (28) plus `Author` and `Collapsed`.

- `Location` and `Corner` are two opposite corners, in any order (H).
- `Text`: `~1` and a CR, LF or CRLF are line breaks, `~2` is `|`, `~~` is
  `~` (H; `~2` and `~~` not seen).
- `TextMargin` is a coordinate; zero or absent is 5 units, 50 mil (H). The
  text frame's rule for an absent margin differs.
- `Alignment`: 0 centred, 1 left, 2 right; absent 0 (M). One description
  of the format numbers 0 left and 1 centre; the source draws by the first
  table, and a test holds that a stored 1 is left.
- `WordWrap`, `ClipToRect`, `Collapsed`: `T`/`F`, absent false.
- `IsSolid`, `ShowBorder`, `LineWidth` are ignored: a note is always
  filled, bordered and drawn at the smallest width (M).
- `Color` (border), `AreaColor` (fill) and `TextColor` (text) default to
  black, also when absent (M; the corpus notes store no `Color` or
  `TextColor`). A note made new in the source editor has the fill
  9895935, `#FFFF96` (pale yellow), with black border and text (H).
- `UniqueID` may be missing (H). `OwnerPartId=-1`, no `OwnerIndex`.

**Parameter set (43).** A directive flag whose foot is `Location`. It owns
parameter records (41) by `OwnerIndex`, counted as for a component's.

- `Orientation`: quarter turns counter-clockwise, 0 along +X (H). `Style`:
  0 large, 1 tiny (M). `Name` is the flag's caption only (H).
- Children by name, case ignored (H): `ClassName` (a net class),
  `DifferentialPair` (`True` marks a pair), `DifferentialPairClassName`
  (a pair class). `Rule` and `CompClassName` are directive names too (M).
- The first `DifferentialPair` child decides the pair, hidden or not (H).
  The source puts one pair set on each wire of a pair, 100 mil apart (H).
- Hidden children are not drawn; visible ones are drawn as text (M).
- A set on a blanket's outline carries the blanket's class (L: in 3 of 3
  corpus cases; nothing in the file links them).

**Blanket (225).** In the `Additional` stream; a sheet object.

- `LocationCount`, `X<i>`, `Y<i>`, then `EXTRALOCATIONCOUNT`, `EX<i>`,
  `EY<i>` numbered on: a closed outline (H, the extra vertices M).
  `Location` and `Corner` are its bounding box (H).
- Line style: the larger of `LineStyle` and `LineStyleExt`; 0 solid, 1
  dashed, 2 dotted, 3 dash-dot (H).
- A blanket with no vertices is degenerate (M).

### Schematic images

From the clean-side spec of #92 (`crates/altium-format/src/sch_image.rs`).

**Image (30).** Routed by its `OwnerIndex` as a shape is:

- no owner, or the sheet record (31): a sheet object, placed;
- a component: inside the part's symbol;
- any other record (the template link, 39, and the records it owns, the
  title-block artwork among them): the template's.

The sample sheet's logo is owned by its template link, record 1.

- `Location` and `Corner`: two opposite corners of the box, in any order.
- `KeepAspect`, `EmbedImage`, `IsSolid` (a border): `T`/`F`, absent false.
- `LineWidth`: the border's width step, 0 (smallest) to 3, absent 0;
  `Color`: the border's colour, `0x00BBGGRR`, absent 0 (black). Read for
  a bordered image only (#108).
- `FileName`: the original path; the image's name in reports.
- `Orientation`: quarter turns, 0 to 3; `RotationAngle`: free degrees.
- `EmbedImage=F` is a linked image: the file the path names is not read.
- `OwnerPartId` (absent -1, every part) and `OwnerPartDisplayMode`
  (absent 0): the unit and display mode of an image inside a part or a
  library symbol, as for any shape (#108).

In a library, an image record sits in its symbol's `Data` stream, read
with the symbol's shapes; its picture is a row of the library's root
`Storage` stream, shared by every symbol, keyed by `FileName` as on a
sheet (#108). **Open:** whether an image in a placed part is stored
turned or mirrored with the part.

**`Storage` stream.** A length word (low 24 bits) and a parameter block
whose `Weight` is the row count (capped at 4096), then the rows. Each row
is a length word, then tag `0xD0`, a name length byte and the name, an
`i32` compressed length and zlib bytes. A row of 16 MiB or more stores its
length in the whole word; the reader takes the whole word only when the
row's own lengths add up to it.

- The rows are indexed without inflating any. Only a row a sheet image
  names is inflated, once however many images name it: to at most
  16 MiB, and 64 MiB for all of a document's rows together.
- Image rows are binary: the length word's top byte is 0x01. A row in
  text mode (top byte 0x00), with another tag, or whose name runs past it
  is not read and marks the stream damaged; fewer rows
  than `Weight` counts does too. An image then not found has "its stored
  bytes are damaged", not "no stored bytes are found".
- A row is found by the image's key: `FileName`, plus
  `|Orientation=<90 n> Degrees` (90, 180 or 270) for a turned image,
  case ignored, the first of a name winning. The ANSI form of `FileName`
  is tried first, then its `%UTF8%` form. A turned image with no
  unturned image of its name falls back to the bare file name.
- A payload is either a bare image (taken by its magic: PNG, JPEG, GIF,
  BMP, EMF, WMF, WebP, SVG) or a wrapper: a BMP preview, a class-name
  length byte and name, then the native bytes. A known class whose native
  bytes are of its kind gives the native picture, the preview kept beside
  it; an unknown class, bytes of another kind, or a metafile
  (`TMetafile`) gives the preview only.

### Integrated library (`.IntLib`)

Observed in a private corpus file (two integrated libraries; no sample is
committed). The compound file holds, at its root:

- `SchLib/<n>.schlib` and `PCBLib/<n>.pcblib`: one embedded library each, in
  numbered streams (one of each in the observed files). The stream is a type
  byte `0x02` followed by a zlib stream (`78 xx`); the inflated bytes are
  themselves a compound file, a complete `.SchLib` or `.PcbLib`, read by the
  existing readers.
- `Version.Txt`: five bytes.
- `LibCrossRef.Txt` and `Parameters   .bin` (three spaces in the name): same
  type byte and zlib framing. The cross-reference opens with a `u32` entry
  count equal to the number of schematic components, then per-entry
  length-prefixed strings (component name, a path inside the file, a
  description, a source path, the footprint name). It is read only as a
  cross-check (count and names), never for bindings. `Parameters` holds
  per-component parameter text and is not read.
- `CKT/<n>.ckt` simulation models in one of the files: not read.

In the observed integrated libraries the embedded footprint library's model
table (`Library/Models/Data`, `Library/ModelsNoEmbed/Data`) is empty while
its component bodies name models by id with no embed flag: the 3D models are
stored nowhere in the file. The root also holds a storage of simulation
model streams (`MDL/<n>.mdl`), one with a type byte `0x00`, one zlib
(type `0x02`); they are not read.

A stream that is empty, has another type byte, does not inflate, or inflates
to something that is not a compound file is an error, as is a file with no
embedded library at all.

### Component bodies and the model table (`.PcbLib`)

Observed in `tests/samples/Simple.PcbLib`.

- A footprint's primitive stream holds record type 12, a component body: the
  common 13-byte header, five bytes, then a length-prefixed text block of
  `KEY=value` pairs. The keys used: `MODELID` (a GUID in braces),
  `MODEL.NAME`, `MODEL.EMBED`, `MODEL.2D.X` / `MODEL.2D.Y` (lengths in mil),
  `MODEL.2D.ROTATION`, `MODEL.3D.ROTX` / `ROTY` / `ROTZ` (degrees),
  `MODEL.3D.DZ` (length), `BODYPROJECTION`, `OVERALLHEIGHT`. Outline geometry
  follows the text and is not read.
- `Library/Models/Data` is a run of length-prefixed text records, one per
  model: `ID` (the GUID a body names), `NAME`, `EMBED`, `ROTX/Y/Z`, `DZ`,
  `CHECKSUM`. Record *i* belongs to stream `Library/Models/<i>`, a bare zlib
  stream (no type byte) holding the model file; in the sample, a STEP file.

### Database library (`.DbLib`)

Observed in a private corpus file. An INI text file in the local code page
(no byte-order mark). `[DatabaseLinks]` holds `ConnectionString`,
`LibraryDatabaseType`, `LibraryDatabasePath`, `DatabasePathRelative`,
`LibrarySearchPath` (folders joined by `;`, relative to the file),
`SearchSubDirectories`, quoting keys and others. Each table is a `[TableN]`
with `TableName`, `SchemaName`, `Enabled` (`True`/`False` or `1`/`0`),
`UserWhere` and `UserWhereText`. Each column mapping is a `[FieldMapN]` with
one `Options=` line of `key=value` pairs joined by `|`: `FieldName`
(`<table>.<column>`), `TableNameOnly`, `FieldNameOnly`, `FieldType`,
`ParameterName` (a parameter, or a reserved name in brackets such as
`[Library Ref]`, `[Footprint Path 2]`), and the add, update and remove modes.
`FieldType=0` marks the key field: exactly one per enabled table. Columns of
a table without a field map exist in the database and are parameters of their
own name. Field maps belong to a table by `TableNameOnly`. Disabled tables
may have no field maps.

### Container time

A library's compound-file root entry may record a modified time; a zero time
reads as 1601 and counts as none (`SchLib::modified`, `PcbLib::modified`).
The library converter stamps its output with the newest of them.

### Implementations (footprint links)

A component's footprint and other model links are records 44 to 48 below the
component record:

- `RECORD=44` is the list, owned by the component.
- `RECORD=45` is one model, owned by the list: `ModelName`, `ModelType`
  (`PCBLIB` for a footprint; other kinds name other models, for example a
  simulation), `IsCurrent=T` on the one in use, plus `DatafileCount`,
  `ModelDatafileEntity0` and `ModelDatafileKind0`. Observed in
  `tests/samples/simple.SchDoc` (`ModelName=R0603L`, `ModelType=PCBLIB`,
  `IsCurrent=T`).
- `RECORD=46` and `RECORD=48` follow each model, owned by it, and carry no
  keys in the samples (`simple.SchDoc`). Pin maps would live below record 46;
  **no sample holds one, so they are not decoded**: `Implementation::pin_map`
  stays empty. A record 46 with keys, or any record 47, sets
  `Implementation::pin_map_unread`, and the converter skips that part
  (`part.pin_map_unread`) instead of binding it 1:1. Decoding needs a sample
  with a non-trivial pin map.
- The `SchLib` samples hold a list (44) with no models at all, so the library
  samples bind no footprints; the binding tests build components in memory.

## PCB (`.PcbDoc`, `.PcbLib`)

**Units.** Binary coordinates are `i32` in 1/10000 mil. Text records carry
a unit suffix (`1574.8031mil`). Y points up. Coordinates are absolute;
`Board6` `ORIGINX/Y` gives the user origin.

**Text streams** (`Board6`, `Nets6`, `Components6`, `Polygons6`, …) are
runs of `[u32 len][params]`.

**Primitive streams** (`Tracks6`, `Arcs6`, `Pads6`, `Vias6`, `Texts6`,
`Fills6`, `Regions6`, `ShapeBasedRegions6`) are runs of
`[u8 type][u32 len][block]...`. Most types
have one block. Texts have two blocks (main, string) and pads have six
(name, three reserved, main, size-and-shape).

The common header of every main block:

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | layer |
| 1 | 1 | flags (bit 2 = *unlocked*; on a pad or a via, bits 5 and 6 = tented top, bottom) |
| 2 | 1 | flags: on a track, arc, fill or region the value exactly 2 = keepout; on a via bit 1 (0x02) = keepout, bit 0 another flag |
| 3 | 2 | net index into `Nets6`, `0xFFFF` = none |
| 5 | 2 | polygon index, `0xFFFF` = none, `0xFFFE` = a piece of an internal plane's outline (not a signal pour's piece; none in the tracks, arcs and fills of the eight boards checked) |
| 7 | 2 | component index into `Components6`, `0xFFFF` = free |
| 9 | 4 | reserved |

**Keepout restrictions (#3).** What a keepout blocks is a bit mask: 0x01
vias, 0x02 tracks, 0x04 copper (pours, regions, fills), 0x08 SMD pads,
0x10 through-hole pads; 0x1F is everything, and higher bits are unknown
(kept as read). A track stores it as 32 bits at offset 45 of its main
block, an arc at 56, a fill at 46, in the full-length block (49, 60 and
50 bytes); shorter, older blocks have no field. A region holds it in its
`KEEPOUTRESTRICTIONS` property (some writers use `KEEPOUTRESTRIC`, read
only when the full key is absent). With no field or property a keepout
blocks everything and anything else nothing. On a keepout the meaning of
0 is not known. Vias and pads carry no keepout mask.

**Pad flags.** On a pad, `0x20` of the first flag byte (offset 1) is its
top face tented (covered by solder mask), `0x40` its bottom face (#41).
A pad on its own mask settings (mask mode 2, "Pad mask and paste
expansion") is tented by these bits; a pad that follows the rule takes
the tenting of the board-wide solder mask rule where that rule saved one
("Design rules"). The two flag bytes also hold test-point flags, which
are not read. A via's tent bits are the same two ("Via mask and
tenting").

- **Open:** the two bits are taken from the issue's description of the
  record, not yet proven from a sample: no pad read so far is tented, and
  none of the sample boards' fab outputs shows a tented pad. If a bit
  means something else, a pad that has it set loses its solder mask
  opening on that face on the converted board (or, on a drilled pad, is
  reported as `pcb.pad_tenting_lost` for nothing), and a pad tented by
  another field keeps its opening. A board with tented pads on each face,
  in both mask modes, with its own fab outputs, would settle it.
- **Open:** that a pad following the rule takes the rule's saved tenting
  over its own bits, and its own bits only for a face the rule saved
  none for, is assumed. If the bits already hold the rule's result, as
  the rule cache does for the expansion, the result is the same; if the
  rule's tenting is not meant to reach pads, a following pad on a board
  whose rule tents loses openings the source keeps.
- **Open:** on a board with narrower mask rules, or whose rules stream
  does not read whole, which rule's tenting covers a following pad is not
  evaluated; the pad keeps its own bits. (When only the board-wide rule's
  value does not read, that rule is still known and its tenting applies.)
  That is reported (`pcb.rule_tenting_unused`) whenever the rules do not
  read and a pad follows the rule; on a board with narrower rules only
  when some mask rule saved tenting or has a tenting field that does not
  read, the board-wide rule's would change a pad, or a following pad's
  bit is set, so a board where no mask rule saves tenting and no
  following pad's bit is set passes unreported (it changes no pad). If a pad's bits are not its
  rule's result, it is tented or open against the source: an opening
  lost, or kept where the source covers it. Evaluating rule scopes, or a
  board whose bits are shown to hold the rule's result, would settle it.
- A tenting field that is empty saves no tenting (as an empty
  `EXPANSIONBOTTOM` keeps no bottom value); a value other than `T`,
  `TRUE`, `1`, `F`, `FALSE` or `0` also saves none and is reported.

The type-specific fields that follow, from offset 13:

| Type | Fields |
|---|---|
| 1 arc | center x, y; radius; start, end (f64 degrees); width |
| 3 via | x, y; diameter; hole; start layer (u8); end layer (u8) |
| 4 track | x1, y1, x2, y2; width |
| 6 fill | x1, y1, x2, y2; rotation (f64) |
| 2 pad (main) | x, y; size top/mid/bottom (x, y each); hole; shape top/mid/bottom (u8: 1 round, 2 rect, 3 octagonal); rotation (f64); plated (u8) |
| 5 text | x, y; height; stroke font (u16); rotation (f64); mirrored (u8); stroke width; is comment (u8); is designator (u8); …; wide-string index (u32 at 115) |
| 11 region | 1 reserved; hole count (u16, at 14); 2 reserved; `[u32 len][params]`; `u32` count; that many (f64 x, f64 y) corners; then per hole a `u32` count and that many (f64 x, f64 y) corners (#34); any bytes after the last hole are of unknown meaning, counted and not read. A record that fits the shape-based twin's count + 1 corners of 37 bytes (then the holes) to its end, and not this layout, is not read whole |

The pad size-and-shape block holds 29 mid-layer sizes (the 29 x values,
then the 29 y values: a pad of unequal sides shows it), 29 mid-layer
shapes, one reserved byte, hole shape (0 round, 1 square, 2 slot), slot
length, hole rotation (f64), 32 copper offsets from the hole (`i32` pairs;
which half is x is not proven, so only "any offset at all" is used), a
"per-layer shapes present" byte, 32 per-layer shapes (9 = rounded
rectangle) and 32 corner radii (percent of half the short side), with
index 0 for the top layer and 31 for the bottom. The hole rotation turns
the slot's axis from the pad's own x axis, counter-clockwise: in the
libraries checked so far, slots along a tall pad's long side carry 90 or
270, the others 0. Whether it also turns with a pad that is itself turned
is not proven (it does not matter for a half turn of a slot centred on its
pad).

- Shown by the object-list export of `simple.PcbDoc`: a pad lists a stack
  mode and a size on the top layer, mid layers 1 to 30 and the bottom
  layer; its pads, all surface pads in the Simple mode, list their top
  size on every layer. That is the size in use, not the bytes stored.
- **Pad stack mode** (#161): the u8 at 62 of the main block: 0 simple
  (one size on every copper layer), 1 top-middle-bottom (the mid size on
  every inner layer), 2 full stack (a size per layer); a main block that
  ends before 62 reads simple. Read as `Pad::stack_mode`; another value
  is kept as stored.
- **Full stack slots** (#161): the main block's mid size (and mid shape)
  is Mid 1; per-layer slot k (0 to 28) is Mid k + 2, so Mid 2 to Mid 30.
  Top and bottom come from the main block only. Confidence in the slot
  order is medium-high: the count matches the samples (a board with Mid 1
  to Mid 4 has the main mid and slots 0 to 2 set) and the reference
  states it, but no sample pad has inner sizes that differ by layer.
  A slot for a mid layer the board does not have can hold 0 or a leftover
  size, so only the slots of the board's own mid layers are read, each by
  its mid number (the stack row's layer id), never by its place in the
  stack. A simple or top-middle-bottom pad does not use the slots.
- **Open (full stack):** what a zero slot on a present mid layer means
  (the reference falls back to the mid size, which the conversion does,
  reported); which store wins when the slots and the per-layer table
  after the ring map disagree (the slots are used, and a differing row is
  reported, #162); a mid layer past Mid 30, which only the table can name
  (the mid size, reported); a plane, which has no slot (the mid size,
  reported).
- **Full stack per-layer table** (#162): the tail of the per-layer block,
  after the 596-byte geometry part and the 32-byte ring map. A u32 row
  count at 628 and a u32 row stride at 632 (15 seen), then count × stride
  bytes of rows from 636; present only when the block is 636 bytes or
  more (a block of 629 to 635 bytes ends inside the count or stride, and
  is reported as a short table; a count of 0 reads as no rows). A row's
  first 15 bytes: i16 layer code (0), u16 layer family (2), u8 shape (4,
  numbered as the main block's), i32 size x (5), i32 size y (9), u16
  corner percent (13); bytes past 15 are not read. The row's
  layer id is (family << 16) | (code as u16): 0x01000001 Top,
  0x01000000 + n + 1 Mid n (n 1 to 30), 0x0100FFFF Bottom. Confidence:
  the offsets, the row layout and the signal ids are high (seen on 18
  full-stack pads on two boards, 37 rows each, block length 1191; simple
  pads with the block hold 1 row, length 651). The rows are not in layer
  order (seen: a base row, Mid 1, Top, Bottom, Mid 2 to Mid 30, then mask
  and paste), so they are looked up by id (high). On every sample pad all
  32 signal rows equal the main block and slots in size and shape, zero
  rows for absent layers and a leftover size on a mid layer the board
  lacks included (high); so the report of a differing row is not
  exercised by a sample. Shape 9 as a rounded rectangle in a row is from
  the reference only (medium; only round rows seen). On round pads some
  rows hold a corner of 50 while the per-layer corners hold 0 (high), so
  a corner is compared only on a rounded rectangle. A stride below 15 or
  rows past the block's end are reference rules (medium): such a table is
  reported and not compared. The family 0x0103 rows (8 top paste, 9
  bottom paste, 10 top solder mask, 11 bottom solder mask) are reference
  numbering (medium) and are not read here, nor is the row 0x01800004
  (equal to the top size on simple pads; meaning unknown).
- **Open (per-layer table):** which store the source draws when the slots
  and the rows disagree; the meaning of the 0x01800004 row and of a round
  row's corner; rows past Mid 30 (codes above 31); non-round shapes in
  rows (none in the samples); the paste and solder mask rows.
- **Simple pads** (#161): a simple pad has its top size on every copper
  layer, so the conversion does not use its stored mid and bottom sizes;
  a stored one that differs is reported (`simple_sizes_differ`), since no
  sample shows what the source draws then (all 1741 simple pads in the
  samples store equal sizes). Its shape codes and per-layer shapes are
  still compared with the top's by the shape report.
- **Top-middle-bottom pads** (#161): the top size on Top, the mid size on
  every inner layer, the bottom size on Bottom; a mid size of 0 x 0 means
  no inner copper (reference only), carried as every inner ring removed.
  No sample pad of this mode has differing sizes or a per-layer block, so
  a pad whose sizes differ is carried as stored and reported as unproven.

**Pad shapes and corners.** Each face keeps its own corner (#54): the top
face is a rounded rectangle when its main shape code or its per-layer
shape (index 0) is 9, with corner radius index 0; the bottom face
likewise from its own main code and index 31. Shape code
4 is a rounded rectangle with its face's corner radius when that is above
0, else round; shape code 5 is an arc, a thermal shape no Signex pad has,
read as round. Any other code but 2, 3 and 9 reads as round.

- **Open:** the indices (0 top, 31 bottom) and the meanings of codes 4
  and 5 are read from the format's description, not yet from a file that
  holds them. If they are wrong, a pad gets another face's corner, or a
  code 4 or 5 pad the wrong shape.
- **Checked, in Signex's fabrication output:** a rounded rectangle's
  opening does not grow its corner radius by the expansion. `pad_marks`
  (`signex-output`, `fab/collect.rs`) grows the pad's size by its
  expansion on each side (`MaskValue::opening`), then `pad_aperture`
  flashes that grown size with the radius `round_radius` gives: the pad's
  `roundrect_ratio` times the grown size's shorter side, at most half of
  it. For a shorter side `s`, ratio `k` and expansion `e`, Signex opens
  with radius `k(s + 2e)`, the source with `ks + e`: equal only when
  `e` is 0 or the corner is fully round (`k` 0.5). Nor does a shrinking
  expansion sharpen the corner: `k(s + 2e)` stays above 0 while the
  opening has a size, so the opening is a plain rectangle only where that
  radius rounds to 0 nm, not wherever the source's `ks + e` is at or
  below 0.
- **Open:** so the mask or paste opening of a rounded pad with an
  expansion differs at its corners (a smaller radius when grown, below a
  fully round corner; a rounded corner where the source's is sharp when
  shrunk). The import does not report it pad by pad; matching the source
  is a change to Signex's fabrication output, not to the import.

**Pad shapes.** Shape code 3 is an octagon. The file stores no cut: the
conversion cuts each corner at 45 degrees, both legs a quarter of the
shorter side (`min(w, h) / 4`), the same in library footprints and on
boards (#42). Such an octagon's area is `short * long - short^2 / 8`. The
source's opening for an expansion `e` is the grown box cut again
(`min(w + 2e, h + 2e) / 4`); the region-cover tests use that outline, but
a Signex board pad's openings are its copper outline, so the board keeps
the copper octagon as the opening (`docs/CONVERSION.md`, "Pad octagon").

- **Open:** the quarter-of-shorter cut is taken from the issue's
  description, not measured from a file or its fab outputs. If the source
  cuts otherwise (a regular octagon cuts about 0.293 of the shorter side),
  octagon copper and mask are off by up to (0.293 - 0.25) times the
  shorter side on each corner leg: the corners too full or too cut. The
  region cover and touch tests use the same outline, so a region drawn on
  a source octagon cut at about 0.293 may no longer cover the 0.25
  octagon: its link to the pad, or the join it makes, is then lost.
- **Open:** which octagon each layer of a pad with per-layer sizes has is
  not found. The conversion keeps each layer's size (`layer_sizes`, as
  for any pad) and the top size's octagon as the one outline; if the
  source cuts each layer by its own size, the bottom and inner copper of
  such a pad is the wrong octagon (reported, `pcb.pad_octagon_layer_shape`).

**Pad mask and paste expansion.** After the plated byte, the pad main
block holds the paste expansion (`i32` coordinate at offset 86), the
solder mask expansion (`i32` at 90), and two mode bytes at 101 and 102,
paste then mask. Each mode byte is the state of a cache:

- 0: read as following the design rule, as 1 is; the value at 86 or 90
  is not trusted as the rule's.
- 1: computed from the rule. The pad follows the design rule, and the
  value at 86 or 90 is the one the board's rules gave the pad at the last
  save (the rule cache).
- 2: manual. The value at 86 or 90 is the pad's own.

The cache matters where the board has narrower mask or paste rules than
its board-wide one, which the conversion does not evaluate: a pad in
state 1 then takes its saved value as its own (`docs/CONVERSION.md`,
"PCB"). A pad in state 0, or in state 1 with no saved value that reads,
has nothing to take and keeps the board's value; such pads are counted.

- Proven by the source tool's own object-list export of `simple.PcbDoc`
  (`tests/samples/simple.csv`, four pads, the same record layout): 86 is
  the paste expansion, 90 the solder mask expansion, mode value 2 Manual
  and 1 From Rule.
- Shown directly by `Simple.PcbLib`: 102 is the mask mode. The pad named
  `… Mask 0.05` and its neighbour differ in meaning only at 102 (2 against
  1) and at 90 (0.05 mm against the rule's 4 mil); 101 is 1 on both.
- **Open:** that 101 is the paste mode follows only by elimination (every
  pad of the export has the two bytes equal), and from the libraries
  checked so far, where a pad with 2 at 101 and 0 at 102 carries a paste
  value of its own at 86 (-1 mm, for example) beside the rule's 4 mil mask.
- Mode value 0 is carried by most pads of the libraries checked so far.
  A pad with it, in a library footprint or on a board, is read as
  following the rule, unreported pad by pad. Any value above 2 refuses a
  library footprint; on a board it is read as following the rule and
  reported pad by pad.
- **Open:** that a pad in mode 0 follows the rule as one in mode 1 does is
  assumed, not yet proven from a sample; a board saved with mode-0 pads
  and its own fab outputs would settle it. `Simple.PcbLib`, saved by the
  source tool, still holds a pad in mode 0.
- The rule cache is shown by `simple.PcbDoc`: its two From Rule pads (mode
  1) hold 4 mil at 90 and 0 at 86, the board-wide rules' values.
- **Open:** what byte 103 means (1 on every pad of the export, which
  shows paste enabled; 0 on most library pads). It is not read.

Pads under paste regions carry mode 2 and a value far below minus half the
pad (-99999 mil, -1000 mm), which removes their own paste. Older blocks
too short to hold offset 102 read as following the rule.

A pad on its own mask settings (mode 2) may measure its solder mask from
its hole edge (#47): bit 0x01 of the byte at offset 125. Its opening is
then a disk of the hole's diameter plus twice its expansion, whatever its
copper; under the rule the bit is ignored, and a block too short to hold
the byte reads as clear.

- **Open:** the offset, the bit and its meaning come from one read, not
  yet from a capture with its fab outputs. If they mean something else, a
  manual round drilled pad with the bit set gets its mask opening sized to
  a disk the source does not open (or other pads are reported for
  nothing), and a pad that does measure from its hole keeps its copper's
  opening.
- **Open:** a slot or a square hole measured from its edge is taken to open
  the hole's own shape grown by the expansion, not a disk; no read shows
  it. Such a pad is not held, and is reported.
- **Open:** a separate bottom value (#44) on such a pad is taken to grow
  the bottom face's disk, as the top value grows the top one; no read
  shows it.

A pad on its own mask settings (mode 2) may keep a separate bottom solder
mask expansion (#44): a flag byte at offset 120 (nonzero = set) and the
bottom value, an `i32` coordinate, at 121. With the flag set, the bottom
face uses that value in place of the one at 90; with it clear, under the
rule, or in a block too short to hold both, the bottom takes the top
value.

- **Open:** the two offsets and the flag's meaning come from the issue's
  description, not from a sample: no pad read so far sets the flag. If
  they mean something else, a pad whose byte at 120 is nonzero has its
  bottom opening sized by four unrelated bytes, or a real bottom value is
  missed and the bottom is sized from the top value.
- **Open:** a solder mask rule's own separate bottom value is assumed to
  be its `EXPANSIONBOTTOM` when `USESEPARATEEXPANSIONS` is set (the
  fields that choose the bottom tenting, "Design rules"). It is read only
  to report that it differs from the top value
  (`pcb.mask_rule_bottom_unheld`); it is not applied, so a pad that
  follows such a rule has its bottom opening sized from the rule's top
  value.

**Custom mask shapes.** `CustomMaskShapes/Data` holds one record per pad
whose paste or solder mask opening a shape of its own replaces (#45).
`PRIMITIVEINDEX` is the pad's place in the board's pad list, from 0.
Each slot `SPM<n>.` (or, when no `SPM0.` key exists, the older `S<n>.`)
has `LAYER` (`TOPPASTE`, `BOTTOMPASTE`, `TOPSOLDER`, `BOTTOMSOLDER`),
`SHAPE` (`ROUND`, `RECTANGLE`, `OCTAGONAL`, `ROUNDEDRECTANGLE`,
`CUSTOM`), `XSIZE` and `YSIZE` (1/10000 mil), `CRPCT` (corner percent,
missing reads 50, clamped to 0..100), and `XOFFSET`, `YOFFSET` (absent
reads 0); slots are read for n = 0, 1, … while `LAYER` names one of the
four. A slot replaces the pad's opening on its layer: a paste or solder
mask region linked to the pad on that layer (its `PADINDEX`, the pad's
record from 1 as for copper regions, 0 no link) is the opening; with
none, the source opens
nothing there. The slot's own shape is not drawn: a reference toolkit can
draw it, but the source's outputs do not.

- **Open:** that the stream is a run of `[u32 len][params]` records, as
  the other text streams are, is assumed; no sample holds it. If it is
  framed otherwise, it does not read and is reported
  (`pcb.mask_shapes_unread`), and the pads keep their openings.
- **Open:** a paste or solder mask region's `PADINDEX` is read the way a
  copper region's is: the pad's record in the board's pad stream, from 1,
  with 0 no link (`Pad::record`, `Region::pad_record`). That reading was
  measured on one board's copper regions ("Copper regions linked to a
  pad") and is assumed for opening regions, not proven by a capture of
  one. The pad must lie under the region to be linked; a wrong
  reading leaves a region unlinked (reported) or, where another pad
  happens to lie under it, links the wrong pad, whose paste opening it
  then replaces.

### Removed pad and via rings

"Legacy copper index" means 0 = top, 1..30 = Mid 1..30, 31 = bottom (#125).

- **Via** (`Vias6/Data`, type byte 3, one length-prefixed block): the
  removed-ring map is 32 bytes at 209..240 of the block, one per legacy
  copper index. A byte that is not 0 means the ring is removed. Bytes
  past the block's length read as 0. Byte 241 that follows is not part
  of the map.
- **Pad** (`Pads6/Data`): the map is 32 bytes at 596..627 of the sixth
  block (the per-layer size-and-shape block), right after its 596-byte
  geometry part. The encoding is the same. A block of 0 or 596 bytes
  holds no map, and a partial one reads the bytes it holds.
- **Confirmed** for vias on three corpus boards with removed rings
  (bunny_brain, loz-old-man, hydroscope). Their bytes fall on inner
  indexes only: hydroscope's 290 vias all have index 1 (Mid 1), the one
  inner signal layer above its plane.
- **Not confirmed:**
  - which inner layer each byte names on a bottom-side pad (the map
    follows the side flip);
  - whether the stack-table rows written after a via with removed rings
    must be read;
  - what the templates' `REMOVEUNUSED` key does.
  No corpus pad has a ring removed.

### Via mask and tenting

A via's solder mask settings (#169). Offsets count from the first byte
of the via's block; a block that ends before a field reads it as 0,
except the top expansion: a block shorter than 58 bytes saves none.

| Offset | Size | Field |
|---|---|---|
| 1 | 1 | bit 0x20 top side tented, 0x40 bottom side tented; 0x80 test point top, 0x04 unlocked, 0x02 polygon outline, 0x01 selected, 0x08 unknown (set on every corpus via) |
| 2 | 1 | 0x01 test point bottom, 0x02 keepout |
| 29, 30 | 1, 1 | start and end copper layer (1 top, 32 bottom) |
| 54 | 4 | i32 solder mask expansion, top (1/10000 mil); in rule mode the value the rules gave at the last save |
| 66 | 1 | mask mode: 2 own (Manual), 0 or 1 rule; any other value is read as rule, with no saved value |
| 209 | 32 | removed-ring map ("Removed pad and via rings") |
| 241 | 1 | not 0: the bottom has its own expansion |
| 242 | 4 | i32 bottom expansion, used only when byte 241 is not 0 (else the bottom copies the top) |
| 246, 250 | 4, 4 | u32 stack table count C and row length S, read only from a block longer than 254 bytes |
| 258 + K | 1 | bit 0x01: the expansion is measured from the hole edge |
| T + 21 + H | 1 | "tenting follows rule": not 0 opens a rule-mode via that no rule covers |

- **Shifts.** K is C × S when the block is longer than 254 bytes and
  both are positive, else 0; every later fixed field moves by K: the
  hole-edge byte is at 258 + K, the tail starts at T = 299 + K. H is the
  thermal table's length: a u32 count and a u32 row length at T + 1;
  when both are positive and 312 + K + count × row length is less than
  the block's length, H is their product, else 0. On loz-old-man most
  vias have C = 1, S = 9: byte 258 holds a stack row byte (0x40 or
  0x30) and the hole-edge byte is at 267.
- **Sides.** Each side is decided on its own. A tented side opens no
  mask whatever its expansion; an open side opens the via's diameter
  plus twice that side's expansion (from the hole with the flag). Bit
  0x20 is the side of layer 1; the bottom is not mirrored.
- **Confirmed** on loz-old-man: 687 vias, all Manual with 4 mil and a
  follows-rule byte of 1. Six have byte 1 = 0x2C (top tented, bottom
  open), the rest 0x6C (both tented); the source's bottom mask output
  flashes a 0.7112 mm opening (20 mil + 2 × 4 mil) at exactly those six
  and nothing at any via on the top mask.
- **Not confirmed:**
  - mode byte 0 read as rule (no corpus via has it);
  - the rule-mode reading: a rule's saved tenting decides a side, the
    via's bit where it saved none; with no rule matched, the
    follows-rule byte opens both sides at the 4 mil default;
  - with no rule matched and the follows-rule byte 0, the via's own bits
    at the 4 mil default on both sides, not its saved values (#196; no
    corpus via is in this state);
  - the follows-rule byte's place after a thermal table;
  - a fallback shift of 9 for a 330-byte or longer via in the external
    stack mode when the table gives none, which no corpus via needs and
    which is not read;
  - whether the hole-edge flag applies to a via that follows the rules;
    it is carried only for a via on its own settings, as for pads.

### Board text fonts

In the main block of a text record (`Texts6/Data`, type 5), offsets are from the layer byte (#126):

- **Font kind**, a u8 at 43: 0 stroke, 1 TrueType, 2 barcode. A block of 230 bytes or more has a copy at 160, and the copy decides. A barcode keeps 0 at 43 and has 2 only at 160. A block too short for the byte reads stroke. The reader keeps any other value as stored, and the importer counts it as TrueType.
- **TrueType font name**, 64 bytes (32 UTF-16LE units) at 46..110. The name ends at the first NUL unit, and the bytes after it are leftovers that are not decoded. It is read only for a TrueType text: a stroke text holds a stale name there. The reader trims spaces from the name (#145). An empty or blank name, or a block too short for the whole field, reads Arial.
- **Inverted**, a u8 at 110: any value but 0 is inverted, and a block too short for it reads off. The flag decides a TrueType text's knockout. A stroke text is drawn plainly with it, and a barcode has its own flag.
- **Bold**, a u8 at 44, and **italic**, a u8 at 45 (#145): any value but 0 is set, and a block that ends before the byte reads off. Both apply to TrueType text only; bold is 0 on every stroke sample. Italic is never set on a sample, so its place comes from the reference material only.
- **Inverted margin**, a u32 at 111..115 in internal units (1/10000 mil, #145): how far the knockout box reaches past the glyphs on every side. It is stale on a text that is not inverted, and a block that ends before its last byte has none.
- **Use inverted rectangle**, a u8 at 123 (#145): when set, the knockout box is the saved text box (an i32 width at 124 and height at 128) instead of the glyphs plus the margin. On the samples it is set on every inverted text.
- **Seen on samples:** every sample record has a 252-byte block and none is a barcode. Barcodes and the shorter blocks come from the reference material only.
- **TrueType height** (#180): a TrueType text's height is its face's cell height, the `OS/2` Windows ascent plus descent in font units scaled to the height, not its cap height: one em is height x units per em / (ascent + descent). For Arial that is 0.895 of the height, and its cap height about 0.64 of it. With no `OS/2` table the `hhea` ascent and descent are used (every face has one); a negative descent counts as 0. Where the text sits: "Board text anchor" below.

### Embedded fonts

The font files a board's strings use can be embedded in the board, in root storage `EmbeddedFonts6` (#168). It holds two streams; no other stream of the sample boards holds a font, and the board settings record names none. Integers are little-endian.

- **`Header`:** a u32, the record count; on the samples it equals the records `Data` holds. The reader reads that many records and counts the bytes after them; without a header it reads every record.
- **`Data`:** records back to back, with no gap, type byte or padding; the last ends at the stream's end. Each record:
  1. **Full name**, **family** and **style**: each a u32 byte length n, then n bytes of UTF-16LE that include one NUL unit ("Arial" is n = 12). An empty name is written as n = 2 with no bytes after it; a length below 3 reads as empty with nothing after it. The NUL is dropped. The style is `Regular`, `Bold` or empty.
  2. **Bold**, **italic** (u8 each, 0 or 1; as saved, not derived from the names) and the **Windows charset** (u8, 1 on every sample).
  3. **Compressed length**, a u32 m, then m bytes of **zlib** (RFC 1950, `78 9C` on the samples) that inflate to one whole TrueType (`00 01 00 00`) or OpenType CFF (`OTTO`) file, whose own family name is the record's family.
- **Seen on samples:** two boards embed 8 and 6 records, commercial system faces (Arial, Arial Bold, Helvetica Bold) beside the boards' own fonts; every payload inflates whole and its checksum holds; italic is never set. A board string names its font by the record's family name (reference material).
- **Reader limits:** a name over 1024 bytes, or a record cut short, stops the read at that record; a payload over 64 MiB is skipped unread; at most 256 records are read.

### Board text anchor

What a text record's position (13, 17) is the anchor of, and which designator or comment a component shows (#160). Offsets are in the main block, as above; each field is read only when the block reaches its end.

- **Shown switches** (component record, `Components6/Data`): `NAMEON` for the designator, `COMMENTON` for the comment, `TRUE` or `FALSE` on the samples. Trimmed and read case-insensitively, `FALSE`, `0`, `NO` and `OFF` are off, anything else on (reference material). Absent, the designator is shown and the comment hidden (reference material; no sample omits them). The text record holds no shown flag, and a hidden designator or comment is still a whole text record: every sample component has one of each.
- **Which text:** the byte at 41 (is designator) or 40 (is comment), of the component at the record's component index; a text with neither, or of no component, is always shown.
- **Auto-position keys** `NAMEAUTOPOSITION` and `COMMENTAUTOPOSITION` (0 manual, 1..9 as the justification below): they do not move the saved text, and are not read.
- **Unframed text** (u8 at 230 is 0): the position is the start of the text's baseline, before the turn. For several lines it is the baseline start of the last line. For a single-line TrueType text the start is its first glyph's ink, not its pen, inverted or not (#192; for an inverted one from the anchor rule, not seen on a saved box): on the samples the saved box (width at 124, height at 128) is the ink's extent at the cell scale, from the first glyph's left edge to the last one's right edge, within 0.1 mil. A CFF face (an `.otf` file) draws the line's ink further along than that (#208), as if the pen stood at the left edge of the face's box: on two sample faces, whose box starts 270 and 163 units before the pen, each line's first ink is that far plus the first glyph's left side bearing past where the TrueType rule puts it, within 0.015 mm on four strings: two unframed and mirrored on the bottom side (one inverted) and two framed left-middle with a snap point, inverted. The `head` box and the CFF font box are equal on both faces, so the samples do not tell which one the source reads; the `head` one is taken. The centred and right columns and an unframed snapped CFF line are not seen; they are taken to move the same way. The justification has no effect unless the snap point applies.
- **Framed text** (u8 at 230 not 0): the position is the frame's lower-left corner; the frame is 0..width (i32 at 124) by 0..height (i32 at 128), internal units, before the turn, and the lines sit in it by the justification. On the samples a TrueType text that is not inverted sits inset by its margin (u32 at 111, the inverted margin field, read though the text is not inverted) on the justified sides: framed left-bottom, the baseline is the margin up from the frame's bottom and the first glyph's stated left edge the margin in from its left, within 0.01 mm; framed left-middle, the first ink is the margin in and the line is centred up. An inverted one sits the same way: on one sample board an inverted string framed centre-middle has its ink, not its advance box, centred across, and inverted pin numbers framed centre-bottom with a 5 mil margin have their baseline 5 mil up from the frame's bottom. A line with no ink (no glyph states a box) is placed by its advance box with no margin, and a negative margin is read as 0; neither is seen on a sample.
- **Mirror and turn:** mirror first (negate the text's own x about the position), then turn counter-clockwise by the rotation, about the position.
- **Justification**, a u8 at 132: 1..9, column `(j-1)/3` (left, centre, right), row `(j-1)%3` (top, middle, bottom); 0 or absent is left-bottom. Values past 9 are not described.
- **Snap point:** when the u8 at 240 (justification valid) is not 0 and neither i32 at 244 (x) nor 248 (y) is `i32::MIN`, the point the justification names on the text's box is put on the snap point, and the stored position is not used (#190): the text's origin is the snap point less the offset to that point, half the box's width and height in the justification's column and row floored in internal units, mirrored and turned with the text and rounded. The box is the frame for a framed text (0..width by 0..height from its corner). For one line of a TrueType text, it is the glyph boxes from the first ink and the baseline, widened over every space from its pen to its advance, grown on every side by the margin, inverted or not (whether a text that is not inverted is grown is not established). For a footprint's stroke designator or comment, the importer reads the box as the ink box grown by half the stroke width on every side (strokes are centrelines) and by the inverted margin unless the text is inverted (#160). On one sample board a centred, mirrored, inverted TrueType string has its snap point about 20 mm from its stored position, and its knockout is centred on the snap point. On the samples the saved position already matches the snap point for stroke texts; the justification is valid on almost every designator and comment, all centred.

### Board dimensions

From the clean-side spec of #97 (`crates/altium-format/src/pcb_dimensions.rs`).

- Board files only: `Dimensions6/Data`. `Dimensions6/Header` holds a
  record count, not read: the stream is walked to its end.
- A record: one byte, the kind; one byte, always 0, kept unread; a `u32`
  length L; L bytes of property text ending in a NUL (L counts it). No
  second length inside. The walk stops when fewer than 6 bytes remain or
  L runs past the stream, keeping the records before and counting the
  bytes left unread for a report; at most 100 000 records are read.
- The text is the usual `|KEY=VALUE` list, Windows-1252, the first of a
  repeated key winning. `UNICODE=EXISTS` is a marker only. A
  `UNICODE__<KEY>` list of decimal UTF-16 units replaces `<KEY>` only when
  it has as many units as the plain value has bytes.
- Lengths are `mil` text (a bare number is mils too), angles
  ` 1.80000000000000E+0002`-style reals in degrees, booleans `TRUE`.
- `DIMENSIONKIND` is the kind, winning over the byte: 1 linear, 2
  angular, 3 radial, 4 leader (layout unknown), 5 datum, 6 baseline, 7
  centre, 8 older format, 9 linear diameter, 10 radial diameter.
- Layer: no layer byte. The first of `LAYER_V7`, `DIMENSIONLAYER_V7`,
  `V7_LAYER`, `DIMENSIONLAYER`, `LAYER` that parses as a layer token. A
  dimension on Mechanical 17 and up may store the token directly
  (`LAYER=MECHANICAL24`) or as `LAYER=MECHANICAL16` with the exact token
  in `LAYER_V7`; both are read, and the second is no disagreement where
  the exact-layer key (`LAYER_V7`, `DIMENSIONLAYER_V7`, `V7_LAYER`) wins.
- References: `REFERENCES_COUNT`, not trusted: the reader stops at the
  first index with neither X nor Y, and takes no more than the record has
  pairs. Per i `REFERENCE<i>POINTX/Y` (the measured point; one of the two
  missing is marked, never read as 0), `REFERENCE<i>OBJECTSTRING` (wins) or
  `REFERENCE<i>OBJECTID` (1 arc, 2 pad, 3 via, 4 track, 5 text, 6 fill,
  11 region, 25 board outline, -1 none), `REFERENCE<i>PRIM` (index in
  that family's stream as read; -1 none), `REFERENCE<i>ANCHOR`.
- A linear dimension measures its two reference points projected on the
  line through `TEXTX/Y` at `ANGLE`; a radial one the radius of the arc
  (from the arc record) or half the pad's top width its first reference
  names. `X1/Y1/X2/Y2` are not the measured points.
- Text: `TEXTHEIGHT`, `TEXTPRECISION`, `TEXTDIMENSIONUNIT`, `TEXTFORMAT`
  (`10` number only, `10mil` with the unit, `10 (mil)` bracketed); the
  prefix and suffix from `TEXTPREFIXUNIV` / `TEXTSUFFIXUNIV` (UTF-16
  units) when present, else the plain copy, where byte 0xFF is a space;
  `TEXTPOSITION`, and `TEXT<n>X/Y/ANGLE/MIRROR` for n from 1.

### Copper regions linked to a pad

On a board, a copper region's `PADINDEX` names its pad by record: the
pad's place among the records of the board's pad stream (`Pads6`), from
1 (`Pad::record`, `Region::pad_record`). Measured on one board: all 66 of
its custom pads are top-layer kind-0 regions in no component, with no
holes and nothing after their corners, and each region's `PADINDEX`
names, by record, a placeholder pad whose centre lies in the region
(66/66). The conversion gives that pad the region as its outline (#48),
in a placed footprint before searching by place.

- **Open:** measured on one board only, whose pads are all in one pad
  stream in one order. A board that stores pads otherwise (another stream,
  or records the reader skips) would make the record name another pad; the
  pad must still be a surface pad on the region's layer that the region
  covers, else the region stays copper, reported.
- With a custom mask shape on its face, a linked solder mask region is
  the opening, as a paste one is: the pad lists no mask layer there.
- **Open:** what a solder mask region linked to a pad does to the opening
  when no custom mask shape names that face is not known; the mask is left
  as computed. If the source opens the region in place of the computed
  mask, the board opens both: the region as a drawing and the computed
  opening.
- A region whose `PADINDEX` names a pad the board does not have is drawn
  nowhere by the source, and is not imported.
- **Open:** the units of a `CUSTOM` slot's sizes; the slot is not drawn,
  so only whether a region is drawn there is read.

### Shape-based regions

`ShapeBasedRegions6/Data` is a primitive stream of region records (type
11) holding the solid pieces of the board's pours' saved fill, with arcs
on their outlines (#193). It is read into `PcbDoc::shape_regions`, kept
apart from `Regions6`, and not imported.

| Offset | Size | Field |
|---|---|---|
| 0 | 13 | the common header (above); the polygon index names the pour |
| 13 | 1 | reserved |
| 14 | 2 | hole count (u16) |
| 16 | 2 | reserved (meaning not known) |
| 18 | | `[u32 len][params]` |
| | 4 | corner count C (u32); C + 1 corners follow, the last closing the ring |
| | 37 each | corner: u8 arc flag (not 0 = the segment is an arc), i32 x, y, centre x, centre y, radius (1/10000 mil), f64 start, end angle (degrees) |
| | | per hole: u32 count, then that many (f64 x, f64 y) corners in 1/10000 mil, straight segments only |

Corners and holes are kept as stored: the closing corner stays, and no
hole is dropped. A record that does not read ends the stream; the
records before it are kept (`unread`, `error`). A hole that does not
read leaves the region's holes unknown (`holes_unread`). Records of
other types are counted (`skipped`), and a type 0 ends the stream; data
after it counts as one more skipped record.

Region keys (both streams):

| Key | Read as | Meaning |
|---|---|---|
| `ISSHAPEBASED` | `stated_shape_based()`, `None` when absent | TRUE on a shape-based record, FALSE on a straight-segment one |
| `SUBPOLYINDEX` | `sub_polygon_index()` | the sub-polygon number within the pour, -1 off a pour; exact meaning not known |

Twin records: a solid piece is usually saved in both streams. Only a
`ShapeBasedRegions6` record saying TRUE and a `Regions6` record saying
FALSE count; a `Regions6` record saying TRUE is left out when the board
has shape-based records. Pairs match by the primitive GUID table, else
by layer and identity with contours equal within 100 nm; one of each
pair is drawn (inferred, not proven).

The converter applies the rule to a pour's stored fill (#193): a
`Regions6` piece of the pour counts unless it says TRUE on a board with
shape-based records (a piece that states no `ISSHAPEBASED` counts). A
pour with a counting `ShapeBasedRegions6` piece carries no stored fill,
since pairs are not matched yet, and neither does a pour one of whose
`Regions6` pieces the rule leaves out (its twin is not read as a fill),
nor any pour when the shape-based stream did not read to its end. A pour
is carried whole or not at all. On the eight sample boards checked,
every pour piece is a `Regions6` record saying FALSE (KIND 0, the ring
not closed on its first corner), and its shape-based twin says FALSE
too, so no pair needs matching there.

Seen in `tests/samples/simple.PcbDoc`: its two shape-based records read
to their ends with this layout. One is a piece of pour 0, of 18 straight
corners, that says `ISSHAPEBASED=FALSE` in this stream (so by the rule
above it does not count); the other is a free cutout (`KIND=1`,
`SUBPOLYINDEX=-1`, TRUE) whose four sides are arcs. In both the closing
corner holds the first corner's point, with its arc flag 0.

Pour keys (`Polygons6`):

| Key | Read as | Meaning |
|---|---|---|
| `SHELVED` | `Polygon::is_shelved()`, FALSE when absent | kept in the file, not active, draws no copper; its saved pieces may still be there. Carried as Signex `Zone::shelved` |
| `COPPERINVALIDATE` | `Polygon::copper_invalidated()`, FALSE when absent | changed since its fill was saved, needs a repour; the saved pieces are still what it last poured. Read, not used |

- **Open:** the five header bytes at 9..13 and the two at 16..17 (a
  union index is believed to sit there); whether a hole of a shape-based
  record can ever hold arcs (the layout has no arc fields there).
- An arc corner whose start or end angle is not a finite number is kept
  as stored, and the region's outline is marked unknown
  (`outline_unread`); a straight corner's angles are not checked. A
  region whose holes do not read counts no trailing bytes.

### Primitive mask and paste openings

A copper region's, fill's, track's or arc's own solder mask and paste
setting is not in its record. It is in `ExtendedPrimitiveInformation/Data`
(#132): records of a `u32` little-endian length, then that many bytes of
`|KEY=VALUE` text ending in a NUL. A zero-length record has no fields; a
length past the stream's end stops the walk, as does a 100 001st record
(the reader's own limit, not the format's). Keys are read in any case.

- A mask record has `TYPE=Mask`; records of another type are not read.
  `PRIMITIVEOBJECTID` names the kind (`Track`, `Arc`, `Fill`, `Region`,
  `Polygon`; compared in any case) and `PRIMITIVEINDEX` the primitive's
  place in its own stream from 0 (`Regions6` for a region, free and
  footprint regions alike; `Fills6` for a fill).
- `SOLDERMASKEXPANSIONMODE` and `PASTEMASKEXPANSIONMODE`: `Rule` or
  `Manual`, matched exactly; anything else (`None`, empty, missing) is no
  opening on that side. A manual side's length is
  `SOLDERMASKEXPANSION_MANUAL` / `PASTEMASKEXPANSION_MANUAL`, a signed
  number of mils with an optional `mil` suffix.
- A primitive with no record opens nothing: the file stores one only where
  a mode is not `None`.
- Rule: the board's solder mask rule (its bottom value on the bottom), 4
  mil without one; the paste rule, 0 without one, no paste where it uses
  no paste. A percent paste rule has no size to take a share of.
- Openings come only from primitives on the top and bottom copper layers;
  a region that is a pad's custom shape is opened by its pad; a polygon or
  board cutout opens no paste. Expansion 0 opens the exact outline; a
  region grows with round corners, a fill's rectangle with sharp ones.
- Measured on our boards: one board holds one record
  (`PRIMITIVEINDEX=3|PRIMITIVEOBJECTID=Region|TYPE=Mask|SOLDERMASKEXPANSIONMODE=Rule|PASTEMASKEXPANSIONMODE=Rule`),
  naming its only top-layer footprint copper region (8 corners), whose
  reference Gerbers open paste on its outline and mask 4 mil wider; two
  boards with a 36-corner footprint copper region on each outer layer have
  an empty stream, and their reference opens nothing over those regions.
- A fill record's i32 at bytes 37..41 and its u8 at 41 (newer files) look
  like solder and paste expansions but do not decide its openings.
- **Open:** the meaning of those fill bytes; manual fills, tracks and arcs
  are not confirmed against the source's output.

**Design rules.** `Rules6/Data` holds one record per rule: a `u16`, a
`u32` length, then that many bytes of `|KEY=VALUE` text ending in a NUL.
`RULEKIND` names the kind (`SolderMaskExpansion`, `PasteMaskExpansion`,
`Clearance`, ...), `SCOPE1EXPRESSION` and `SCOPE2EXPRESSION` the objects it
covers (`All` for the whole board). The solder mask and paste expansion
rules are one-object rules: only `SCOPE1EXPRESSION` decides what they
cover, and `SCOPE2EXPRESSION` is ignored for them. `ENABLED` and
`PRIORITY` (1 first) say whether and in which order a rule applies. A mask
or paste expansion rule
holds its value in `EXPANSION` as a length with its unit (`4mil`). The
solder mask rule's fields are `EXPANSION`, `USESEPARATEEXPANSIONS`,
`EXPANSIONBOTTOM`, `SOLDERMASKFROMHOLE`, `ISTENTINGTOP` and
`ISTENTINGBOTTOM`. Its bottom face copies its top unless
`USESEPARATEEXPANSIONS` is set and `EXPANSIONBOTTOM` is not empty. The
tenting of each face is read (`ISTENTINGTOP`, and `ISTENTINGBOTTOM` for
a separate bottom); a face whose field is absent has no saved tenting
(#41). Only `EXPANSION` is read as the value: a separate bottom value
and `SOLDERMASKFROMHOLE` are not.

A clearance rule (`Clearance`, and `BoardOutlineClearance` with the same
fields) holds `GAP`, `GENERICCLEARANCE`,
`IGNOREPADTOPADCLEARANCEINFOOTPRINT` and `OBJECTCLEARANCES` (#155). Its
generic value is `GENERICCLEARANCE`, else `GAP`, else 10 mil.
`OBJECTCLEARANCES` is a `;`-separated list of
`ClearanceObj_<A>-ClearanceObj_<B>:<value>`, the value a plain
non-negative integer in 0.0001 mil (not a length with a unit); a pair is
unordered, a pair not listed takes the generic value, and a malformed or
repeated pair does not read. The object kinds are `Arc`, `Track`,
`SMDPad`, `THPad`, `Via`, `Fill`, `Poly`, `Region`, `Text` and `Hole`.
A pair's value is settled in this order: with neither `GAP` nor
`GENERICCLEARANCE`, every pair with `Hole` is 0; an `OBJECTCLEARANCES`
key, even an empty one, replaces those zeros with its table; with no
`IGNOREPADTOPADCLEARANCEINFOOTPRINT` key, every pair with `Hole` is 0
again, whatever the table says. So a key that is present and one that is
absent differ. `NETSCOPE` `AnyNet` or `SameNetOnly` turns the check on
for copper of one net; `LAYERKIND` `AdjacentLayer` turns it on for
copper on adjacent layers.

- **Open:** the clearance rule's fields, the 0.0001 mil unit and the
  order of the implied zeros are from a reader's notes, not yet proven
  from a sample with such a rule and its own check results.
- **Open:** what `IGNOREPADTOPADCLEARANCEINFOOTPRINT=TRUE` changes beyond
  the key's presence (above) is not known; the importer says such a rule
  and does not carry the setting.

A width rule (`Width`, also spelled `MaxMinWidth`) holds `MINLIMIT`,
`PREFEREDWIDTH` (one R) and `MAXLIMIT`; the minimum and the maximum, 10 mil
when absent, are what is checked. A key `<LAYER>_MINWIDTH`,
`<LAYER>_PREFWIDTH` or `<LAYER>_MAXWIDTH` holds the value on one copper
layer and wins there; the layer is written in upper case letters and
digits (`TOPLAYER`, `BOTTOMLAYER`, `MIDLAYER<n>`). `IMPEDANCEPROFILEDRIVEN`,
`IMPEDANCEPROFILEID`, `IMPEDANCEPROFILEVALUE`, `FAVIMP`, `MINIMP` and
`MAXIMP` may be present. A routing via rule (`RoutingVias`, also
`RoutingViaStyle`) holds `VIASTYLE`, the via diameter as `MINWIDTH`,
`WIDTH` and `MAXWIDTH` (smallest, preferred, largest) and the drill as
`MINHOLEWIDTH`, `HOLEWIDTH` and `MAXHOLEWIDTH`; no default is known for an
absent one. A hole size rule (`HoleSize`, also `MaxMinHoleSize`) holds
`ABSOLUTEVALUES`, `MINLIMIT`, `MAXLIMIT`, `MINPERCENT` and `MAXPERCENT`. It
is absolute unless `ABSOLUTEVALUES` is false (absent is absolute):
absolute, its limits default to 1 mil and 100 mil; in percent, the hole is
measured against the smallest land, 20 % and 80 % by default. A bound of 0
is not checked. Lengths are written in mil (`8mil`); other units and a
bare number (mil) are read too.

A hole to hole rule (`HoleToHoleClearance`) holds `GAP` (10 mil when
absent; 0 or less checks nothing) and `ALLOWSTACKEDMICROVIAS`; holes of
one object, and holes whose layer spans do not overlap, are not checked
against each other, and with `ALLOWSTACKEDMICROVIAS` spans that touch end
to end at 0 are allowed. A solder mask sliver rule
(`MinimumSolderMaskSliver`) holds `MINSOLDERMASKWIDTH`, a silk to silk
rule (`SilkToSilkClearance`) `SILKTOSILKCLEARANCE`. A component clearance
rule (`ComponentClearance`) holds `GAP` (the horizontal gap),
`VERTICALGAP`, `COLLISIONCHECKMODE`, `SHOWDISTANCES`,
`DONOTCHECKWITHOUT3DBODY`, `CHECKBYBOUNDARY` and `VERTICALMODE`. A height
rule (`Height`, also `MaxMinHeight`) holds `MINHEIGHT`, `PREFHEIGHT` and
`MAXHEIGHT`. No default is known for these fields, except the hole to
hole gap.

A silk to solder mask rule (`SilkToSolderMaskClearance`) holds
`MINSILKSCREENTOMASKGAP` and `CLEARANCETOEXPOSEDCOPPER`, no known
default. A short circuit rule (`ShortCircuit`) holds `ALLOWED`: copper
of different nets on one layer within 1 nm is a short unless the
winning rule allows it. An unrouted net rule (`UnRoutedNet`, also
`BrokenNet`) has no fields of its own. A differential pair routing rule
(`DiffPairsRouting`) holds `MINLIMIT`, `MAXLIMIT` (likely gap limits),
`MOSTFREQGAP` (the preferred gap), `MAXUNCOUPLEDLENGTH`, the impedance
profile fields, and per layer `<LAYER>_MINWIDTH`, `_PREFWIDTH`,
`_MAXWIDTH`, `_MINGAP`, `_PREFGAP`, `_MAXGAP`; no known defaults. A
plane connect rule (`PlaneConnect`, also `PowerPlaneConnectStyle`) holds
`PLANECONNECTSTYLE` (relief), `RELIEFAIRGAP` (10 mil),
`RELIEFCONDUCTORWIDTH` (10 mil), `RELIEFENTRIES` (4) and
`RELIEFEXPANSION` (20 mil); unprefixed keys are the rule's own, and
`PAD.` / `VIA.` copies override them for pads and vias, taking missing
fields from the rule's own. Styles: `Direct` / `DirectConnect` /
`(e)DirectConnectToPlane` direct, `Relief` / `ReliefConnect` /
`(e)ReliefConnectToPlane` relief, `NoConnect` / `eNoConnect` none, any
case. A plane clearance rule (`PlaneClearance`, also
`PowerPlaneClearance`) holds `CLEARANCE` (20 mil), the clearance round a
hole of another net on a plane. On a plane's film a hole of another net,
or of no net, is an antipad: the drilled hole grown by the clearance
(a disk, a capsule for a slot, a rectangle for a square hole), not grown
from a land; an own-net hole is joined directly, by relief gaps, or
cleared as another net's, by the connect style. A via or pad has no land
on a plane layer (#181).

- **Open:** the width, routing via and hole size fields are from a
  reader's notes, not yet proven from a sample with such a rule and its
  own check results.
- **Open:** only a hole size bound of 0 and a hole to hole gap of 0 are
  known not to be checked. A width or via limit of 0, and a sliver, silk
  to silk, component clearance or largest height of 0, are read the same
  way (no limit) by the importer; that is not proven.
- **Open:** the check, pair and plane fields are from a reader's notes;
  which layer a pair rule's width applies on when its per-layer widths
  differ, and what a plane rule's scopes cover beyond the plane's net,
  are the importer's reading, not proven.
- **Open:** the spacing and height fields are from a reader's notes, and
  that a height rule's `OnTop` / `OnBottom` scope means the parts on that
  side is the importer's reading, not proven.
- **Open:** a silk to silk gap of 0, and a silk to solder mask gap of 0,
  is written as a 0 limit, which Signex checks as overlap; whether the
  source checks overlap at 0 is not proven.

- Proven by the object-list export of `simple.PcbDoc`: its rules
  `SolderMaskExpansion` (`EXPANSION=4mil`, both scopes `All`, priority 1)
  and `PasteMaskExpansion` (`EXPANSION=0mil`) are the export's Solder Mask
  Expansion Rule (Expansion = 0.1016mm, scope All, priority 1) and Paste
  Mask Expansion Rule (0mm), and the export's two From Rule pads report a
  0.1016 mm mask and 0 mm paste expansion. Its 35 records fill the
  16604-byte stream end to end (the export lists 34 rules).
- **Open:** that only `SCOPE1EXPRESSION` decides what a solder mask or
  paste expansion rule covers is assumed, not yet proven from a sample:
  both rules of `simple.PcbDoc` have `All` in both scopes. A board with
  such a rule whose second scope is narrower, and its own fab outputs,
  would settle it.
- **Open:** what the `u16` counts. It differs by kind in the sample (13 for
  the mask rule, 14 for paste, 62 for the first rule); the kind is read
  from `RULEKIND`, not from it.
- **Open:** how a rule with separate top and bottom mask values or
  `ISTENTINGBOTTOM` is stored; none is in the sample. A solder mask
  rule's value is its `EXPANSION`; the tenting of each face is carried to
  the pads that follow the rule (#41). The paste rule's `PERCENT` and
  `USEPASTE` are read too (below).

**Scope expressions.** A rule's `SCOPE1EXPRESSION` is a small expression
language, read by the conversion for the solder mask and paste rules
(#50; `docs/CONVERSION.md`, "Solder mask and paste expansion rules").
Text that, trimmed and case-folded, is `all` covers everything without
being parsed; anything else is parsed with no other normalisation (a
leading `=` or a quoted `'All'` does not read).

- Whitespace is any Unicode whitespace; `{…}`, `(*…*)` and `//` to the
  end of the line are comments (an unclosed one does not read). Names
  start with an ASCII letter or `_`, then letters, digits or `_`, case
  ignored; `true` and `false` not followed by `(` are constants. Reserved,
  any case: and, or, xor, not, div, mod, shl, shr, like, between, nil,
  in, is (`in` and `is` never read). Symbols: `( ) , = < > + - * / ] & | ;`
  and `<= >= <> && ||`; a single `&` or `|` is the double one; `[`, `"`
  and any other character do not read. Strings take single quotes only,
  `''` for a quote, no backslash escapes; a control character other than
  tab ends the text badly; `#nnn` is a character code, and touching parts
  join (`'a'#13'b'`). Numbers: integers, reals, `$FF` hex.
- Precedence, lowest first, all left-associative: `&&` `||`; one
  comparison (`= <> < <= > >=`, not chained); `+ - or xor`;
  `* / div mod and like shl shr` and `x between a and b`; then unary
  `not - +`, parentheses, literals, `nil`, names and calls. So
  `IsPad and Net = 'GND'` is `(IsPad and Net) = 'GND'`, which is not read.
  `InNet`, `OnLayer` and `HasFootprint` take one argument, `InComponent`
  one or more; another count does not read. A trailing `;` is allowed.
  Limits, each past which the text does not read: 8192 characters, 2048
  tokens, 512 nodes, nesting 64.
- The supported subset: `and`/`&&`, `or`/`||`, `xor`, `not`, the
  constants, and the predicates `All`, `IsPad`, `IsVia`, `InNet(x)`,
  `InAnyNet`, `InComponent(x, …)`, `InAnyComponent`, `IsFree`,
  `HasFootprint(x)`, `IsSMTPin`, `IsThruPin`, `OnLayer(x)`, `OnTop`/
  `OnTopLayer`, `OnBottom`/`OnBottomLayer`, `OnMultiLayer`, `OnCopper`.
  An argument is a quoted name (compared ASCII case-folded, else as an
  anchored `*`/`?` pattern; not trimmed; `''` and codes-only strings are
  refused) or, except for `OnLayer`, an unquoted name that is not a
  predicate or a property (compared case-folded). Anything else (a
  comparison, arithmetic, `nil`, `between`, another name or call, a bare
  predicate that needs an argument, arguments on one that takes none)
  puts the rule outside the subset.
- Evaluation is two-valued and short-circuit (AND stops on false, OR on
  true, XOR reads both): a fact a pad cannot answer skips the rule only
  where the evaluation reaches it. A pad answers its net's name (a blank
  one is unknown), its component's designator and footprint name (a free
  pad has none; a blank designator never matches, a blank footprint name
  is unknown), its layer's copper class and position, and the classes
  that hold its net, component and pad (#55, "Classes" below).
  `OnLayer`, `IsTestpoint`, `IsFabTestpoint` and `IsAssyTestpoint` are in
  the subset but no pad fact answers them yet: they skip where reached.
  `InRegion`, `InRegionAbsolute` and `WithinRoom` are outside the subset.

**Classes.** `Classes6/Data` holds the board's object classes (#55), as
`[u32 len][params]` records (its `Header` holds their count). Keys
compare case-insensitively and a repeated key keeps its first value.
`NAME` is the class name, not trimmed; `KIND` the kind (0 net, the value
when missing or not a number; 1 component; 3 pad; other codes are kept
by number and not read); `M0`, `M1`, … the members in order, up to the
first missing index (`MEMBERCOUNT` is not read): net names, designators,
or `<designator>-<pad>` (`U1-1`). `SUPERCLASS`, trimmed, `TRUE` (any
case) marks a built-in class (All Nets, All Components, All Pads, …),
recognised by that flag, not by its name, which holds every object of
its kind and has no members. `ENABLED` is not read: a disabled class
counts. Members are object names, never other classes. A net, component
or pad class with a blank name is left out (`pcb.class_unnamed`); a
stream that does not read
leaves every class fact unknown (`pcb.classes_unread`). The signal and
net-group class families live in other streams and are not read.
`KIND=6` is a differential pair class (#107): its members are pair
names; the built-in one (`SUPERCLASS=TRUE`, All Differential Pairs)
holds every pair.

**Differential pairs** (#107). `DifferentialPairs6/Data` holds the
board's differential pairs, framed as `Classes6/Data` (`[u32 len][params]`
records, a NUL at each record's end; its `Header` is 4 bytes): `NAME` is
the pair's name, `POSITIVENETNAME` and `NEGATIVENETNAME` its two nets.
Measured on a private board of ours: 51 records consume the stream
exactly. Our sample has the storage but no pair. A stream that does not
read leaves every pair unknown.

**Matched-length rules** (#107). `RULEKIND=MatchedLengths`. On the board
measured, every rule is enabled, `SCOPE1EXPRESSION` is
`InDifferentialPairClass('<class>')` and `SCOPE2EXPRESSION` is `All`;
`TOLERANCE` is a length (`<n>mil`); `CHECKDIFFPAIRVSDIFFPAIR`,
`CHECKNETSINDIFFPAIR`, `CHECKOTHERS` and `CHECKXSIGNALS` are `TRUE` or
`FALSE`, their meaning not known from our files.

`InNetClass(x)`, `InComponentClass(x)` and `InPadClass(x)` take one
quoted name, compared ASCII-folded and exact (no wildcards); a class
the board does not have gives false. A net class holds a pad whose
net is a member (a pad with no net, or a blank net name: false); a
component class holds its component's designator (a free pad: false;
a blank designator: unknown); a pad class holds `<designator>-<pad>`
(a free pad or a blank designator: unknown; a via: false). A pad that
names a net or component the board does not list leaves all class facts
unknown (net, component and pad).

- **Open:** a component class with no members that is not built-in is
  read as one whose members the original tool computes (the top-side,
  bottom-side, inside- and outside-board classes); no marker key for
  them was found. Its members are unknown: a rule it scopes is skipped.
- **Open:** `InComponentClass` is evaluated by designator, our choice.
- **Open:** how a free pad is named for a pad class was not found.
- **Open:** the names of kind codes 5, 8 and 9.
- **Open:** whether a disabled class should count (it does), and whether
  names should be trimmed (they are not).

- **Open:** which layer names a pad has for `OnLayer`; until known, every
  `OnLayer` skips.
- **Open:** that the testpoint predicates take no argument is the
  conversion's choice, not read from a sample.
- **Open:** no file yet shows how `X and Net = 'GND'` is meant; it is read
  by the precedence above, so the rule is skipped.
- **Open:** the paste default where no rule matches (0) is not confirmed.
- **Open:** field keys are compared case-folded but not trimmed (the
  record reader keeps them as stored): a key written with spaces, as
  ` PRIORITY`, does not read, and the rule is skipped where it may apply.
- **Open:** a pad whose net or component index names none the board
  lists is unknown for that fact: a scope that reaches it skips.
- **Open:** no older scope field was found; a rule with none has an empty
  first scope, which does not read.

The paste rule's fields are `EXPANSION`, `PERCENT` and `USEPASTE` (#43).
`USEPASTE` false gives the pads it covers no paste; so does an
`EXPANSION` at or below -1000 mm (-39370.0787 mil, within 1e-3 mil, as a
value set in mm is saved in whole 1/10000 mil and -1000 mm reads back
about 4e-5 mil above it),
which both no-paste values pads under paste regions carry (-99999 mil and
-1000 mm, "Pad mask and paste expansion") reach and no real expansion
does. A no-paste rule's own value never becomes the board's: the board's
paste value is then no expansion, and each following pad is closed on its
own. A `PERCENT` that reads (a number, `%` allowed) sizes each opening to
`1 + p / 100` times its copper's area, and -100 or less closes it. An
empty field is not set; one that does not read is reported and read as
not set. The sample's paste rule has none of `PERCENT` or `USEPASTE`.

- **Open:** the field names, and that `PERCENT` holds the percent itself
  (rather than switching `EXPANSION` to a percent), come from the issue's
  description, not from a sample. If `PERCENT` is a switch, a rule's
  percent is read as its number (`PERCENT=TRUE` does not read and is
  reported) and its expansion is taken as a length: pads get the wrong
  paste opening.
- **Open:** a rule expansion at or below -1000 mm as "no paste" is
  assumed from the two no-paste values pads carry. If the source reads
  such a rule as a plain (very negative) expansion, the result is the
  same (no paste). If a third no-paste form exists above -1000 mm, a rule
  using it is read as a large shrink: its pads keep a paste layer sized
  by that value, which may or may not close them.
- **Open:** the growth is rounded per side to the file's unit (1/10000
  mil, ties to even), from copper sizes already rounded to 10 nm, and the
  value is then written rounded to 10 nm, so the step that shows is
  10 nm. If the source rounds otherwise (the growth on each axis before
  halving, or to another unit), each opening is off by up to one such
  step per side.
- **Open:** a pad of its own outline (a region shaped it) cannot take the
  percent: Signex keeps such a pad's opening as its outline, so its paste
  stays the copper outline, the whole percent lost (reported pad by pad,
  `pcb.paste_percent_not_carried`). A Signex opening that follows a
  custom pad's grown outline would carry it.
- **Open:** that the bottom face's tenting follows the same copy rule as
  its value (the top's, unless the rule keeps a separate bottom value) is
  assumed from the issue's description, not proven from a sample. If it
  does not, a pad following a rule whose two tenting fields differ gets
  the wrong one on its bottom face: a bottom opening lost, or kept where
  the source covers it. A board whose mask rule tents one face only, with
  and without separate values, and its fab outputs, would settle it.

`WideStrings6` is a run of `[u32 index][u32 byte len][UTF-16LE]`.

**Layers:**

| Id | Layer |
|---|---|
| 1 | top |
| 2–31 | mid 1–30 |
| 32 | bottom |
| 33 | top overlay |
| 34 | bottom overlay |
| 35 | top paste |
| 36 | bottom paste |
| 37 | top solder |
| 38 | bottom solder |
| 39–54 | internal plane 1–16 |
| 55 | drill guide |
| 56 | keep-out |
| 57–72 | mechanical 1–16 |
| 73 | drill drawing |
| 74 | multi-layer |

**`LayerKindMapping`** assigns roles to mechanical layers. It holds a
length-prefixed UTF-16 version string, a `u32` checksum and a `u32` count,
then that many `(u32 layer id, u32 kind)` pairs. The samples confirm these
kinds, by matching them against layer names:

| Kind | Role |
|---|---|
| 1 | assembly top |
| 2 | assembly bottom |
| 11 | courtyard top |
| 12 | courtyard bottom |
| 26 | 3D body top |
| 27 | 3D body bottom |

**Mechanical layers past 16** (#80). The layer byte has no value past
Mechanical 16. A mechanical layer is also named by a 32-bit saved id,
`0x01000000 + (family << 16) + number`: family 0 signal, 1 plane, 2
mechanical (number 1 and up, not capped at 32), 3 system, 4 dielectric.
A primitive on Mechanical 17 and up stores byte 72 (Mechanical 16's) and
its saved id in a side field, read at these offsets of the main subrecord
(of a pad, the fifth subrecord, its main block):

| Primitive | Side field | Present when the subrecord is |
|---|---|---|
| track | `u32` at 41 | 49 bytes (the older 45-byte form has none) |
| arc | `u32` at 52 | 60 bytes |
| fill | `u32` at 42 | 50 bytes |
| text | `u32` at 226 | 230 bytes or more |
| pad | `u32` at 114 | 118 bytes or more |

The importer lets a side id decide the layer only on a placeholder byte
and only into that byte's own family past what the byte names: 72 to
Mechanical 17 and up, 31 to Mid 31 and up, 54 to Plane 17 and up (next
section). An item off its placeholder never moves, so a wrong id cannot
take copper off its layer. The pad offset is proven only by the
samples' pads, none of them past the byte: it is unproven for Mechanical
17+, Mid 31+ and Plane 17+. Zero, missing, of another family or on
another byte: the byte stays. One really on Mechanical 16, Mid 30 or
Plane 16 stores the same byte with that layer's own id
(`0x01020010`, `0x0100001F`, `0x01010010`). Component bodies and regions name such a layer
in a `V7_LAYER` property (`MECHANICAL24`), polygons in `LAYER_V7`.

The header names Mechanical 1..16 in `LAYER<57..72>NAME` and
`MECHENABLED`, and every mechanical layer of 17 and up in a
`LAYERV7_<i>` row group (`LAYERID`, `NAME`, `MECHENABLED`, `MECHKIND`),
read by its `LAYERID`, not by `i`. A group past the sixteenth counts only
with a name; one in the first sixteen with none reads `Mechanical <17+i>`.
The `V9_CACHE_LAYER<N>_` copy is read only when no `LAYERV7_` rows exist.
Numbers 32767 (route guide) and 64530 and up (coverlay) are system
layers, left out. In `LayerKindMapping` a layer of 17 and up is
`0x04000000 + n`; the stream's kind wins over a `MECHKIND` text that
differs.

**Mechanical layer pairs** (#84). The board and library headers name the
mechanical layers that swap when a footprint flips to the bottom as
`MECHPAIR<k>L1` / `MECHPAIR<k>L2`, each a text layer token
(`MECHANICAL<n>`, any n). Pairs mix ranges freely (Mechanical 20 with 4,
24 with 25). The importer reads every `k` present (digits only, no sign
or leading zero), in ascending order, keeping the first value of a
repeated key; an entry with a side missing or a token that names no
mechanical layer is skipped and reported. So that each layer is in one
pair at most, a layer paired with itself, a repeat of a pair (either way
round) and a pair whose layer is already paired are skipped and reported
too: the first pair by `k` wins.

**Copper layers past the byte** (#82). The same placeholder rule holds
for copper, by the format's behaviour (no sample has such a layer): a
primitive on Mid 31 and up stores byte 31 (Mid 30's), one on Plane 17 and
up byte 54 (Plane 16's), with the exact layer in its side id: signal
family `0x01000000 + m + 1` for Mid m (Top is `0x01000001`, Bottom the
special `0x0100FFFF`), plane family `0x01010000 + m`. The importer moves
an item only off its own placeholder and only into that byte's family.

**Layer stack** (#86). The board header can hold three stack row
families at once: V9 rows (`V9_STACK_LAYER<N>_<FIELD>`, chosen when
`V9_MASTERSTACK_ID` is present), V8 rows (`LAYER_V8_<N><FIELD>`, no
underscore between N and the field, chosen when `LAYERMASTERSTACK_V8ID`
is), and the legacy chain (`LAYER<n>NEXT` from Top, when `LAYER1NAME`
is). The newest present alone gives the stack; keys match in any case.
A V9/V8 row's `LAYERID` is its saved id, so these rows name Mid 31 and
up and Plane 17 and up; the stack runs top to bottom in ascending N (a
gap is noted), and a row's Mid number gives no depth. Copper rows carry
`COPTHICK`; dielectric (family 4) and solder mask rows `DIELHEIGHT`,
`DIELCONST`, `DIELTYPE`, `DIELMATERIAL`; a dielectric id is identity
only. V8 goes on past the stack (drill guide, keep-out, the mechanical
and system layers): the importer keeps the rows from the first to the
last copper row, the surface rows above, and as many below as above,
stopping at any row that is no overlay, paste or mask (`0x01030006` to
`0x0103000B`) or dielectric. A deciding key that is blank, or whose rows
hold no copper, falls back to the first family with copper rows, V9
first. A `LAYERID` listed twice keeps its first row. A plane row's
`PULLBACKDISTANCE` gives the pullback of a plane past 16, which has no
`PLANE<n>PULLBACK` key. The legacy chain follows `NEXT` while it
names a copper or plane byte with a `COPTHICK` row and stops at anything
else; it is refused on a loop. Any family's stack that does not run from
Top to Bottom is refused, as its last layer would take the Bottom layer's
place. Solder mask rows are known by id (`0x0103000A` top, `0x0103000B`
bottom); the dielectric
below layer n is `LAYER<n>DIEL*`. Where V9 is chosen and V8 lists other
copper, and where the legacy chain does (compared only when no row is
past the byte), it is noted.

A via record stores only its start and end bytes, so an end on 31 or 54
may be Mid 30 / Plane 16 or any layer past them. The drill pairs
(`LAYERPAIR<k>LOW` / `HIGH`, text tokens `TOP`, `BOTTOM`, `MID<n>`,
`PLANE<n>`; Mid up to 65533, Plane up to 65535, past which the number
would name another layer) resolve it: a pair fits when each via end may
stand for one pair end, either way round. The bytes are a reading of
their own when the stack holds Mid 30 / Plane 16. One reading gives the
span (a pair: provisional, in the via's own order); two or more leave
the bytes (ambiguous); none leaves the bytes. The embedded stack description `V9_STACKCUSTOMDATA` is base64
of zlib-compressed XML whose layer `Id`s are the V9 rows' `ID` GUIDs in
row order. The rows are authoritative: the importer only checks that it
decodes and names the rows in order, notes it when it does not, and adds
no layer from it.

**Library footprints.** Each footprint is a storage whose `Data` stream
starts with `[u32 len][length-prefixed name]` and is followed by
primitive records of any type. The name block holds exactly the string:
its length is one more than the string's length byte. Observed in
`tests/samples/Simple.PcbLib`:

- `Library/Data` follows its header text record with a `u32` count (13) and
  that many `[u32 len][length-prefixed name]` entries, the footprints in
  library order; storage names are cut to 31 characters
  (`SQFP50P800X800X300_HS-33T300X30` holds `…T300X300`), with the cut name
  also listed in `SectionKeys`.
- The root also holds storage `FileVersionInfo` (as do most footprint
  libraries of a private corpus), whose `Data` stream is one
  `[u32 len]|COUNT=n|VER0=…` text record. A record of 125 bytes would look
  like a name block (`|` is 124), so the reader takes as footprints only the
  storages whose name block names an entry of the directory, and reports
  the others (`library.storage_skipped`). Without a directory, a name block
  must hold exactly one length-prefixed string. `Library` is skipped by name.

## Project (`.PrjPcb`)

INI text. Each `[DocumentN]` section names one document in
`DocumentPath`. `[ParameterN]` sections hold `Name` / `Value` pairs.
