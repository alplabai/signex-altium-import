# Conversion rules

How Altium concepts land in Signex, and where the result is approximate.
Each approximation is also counted in the run's report.

## Frames

- **Schematic:** Altium mils, Y up, from the bottom-left of the sheet map
  to Signex mm, Y down, from the top-left: `(x, H - y)` with `H` the Altium
  sheet height. The paper size is the nearest Signex paper.
- **Symbols:** each placed component's children are pulled back into
  symbol-local coordinates and embedded as a `lib_symbol`. Signex's
  `SymbolTransform` then reproduces every point exactly; the unit tests
  check all 8 rotation and mirror combinations. Identical symbols share
  one `lib_symbol`. A library reference whose geometry differs between
  placements gets numbered variants (`import:R~2`).
- **PCB:** mils, Y up, absolute coordinates map to mm, Y down, with the
  board outline's top-left at (0, 0). Pads and footprint graphics are
  footprint-local, matching how the Signex renderer places them: Signex
  mirrors local x on a bottom-side footprint, so the local coordinates
  written for one undo that mirror as well as the footprint's turn.
- **Turns:** Altium turns counter-clockwise with Y up; on Signex's Y-down
  board the same visual turn is negative. A footprint's turn `c` becomes
  `-c`, a free text's turn `t` becomes `-t`, and a text inside a footprint
  gets the own turn `c - t` on top and `t - c` on the bottom (where
  Signex counts own turns the other way).
- **Names:** the output names no source tool. The generator is
  `signex-import` and a symbol's library id is `import:<library
  reference>`.
- **Lengths** are rounded to 10 nm. Altium's internal unit is 2.54 nm, so
  rounding recovers mm-designed values exactly.

## Schematic

| Altium | Signex |
|---|---|
| Component | `Symbol` and an embedded `LibSymbol`. Designator → reference, `Value` (else resolved `Comment`) → value, current PCB footprint model → footprint, the other parameters → fields. |
| Part *n* of a multi-part component | `unit` *n*. Graphics with `OwnerPartId` -1 are shared (unit 0). |
| Pin | Pin at its electrical end, rotated to point at the body. Electrical type → `PinDirection`; clock and dot → `PinShapeStyle`. |
| Overlined names (`E\N\`) | The source bars the character before each backslash and shows none of them: a leading backslash bars nothing, a doubled one bars the same character again. Such a name is written in Signex's overbar markup, each run of barred characters as one `_~…~_` (`E\N\` → `_~EN~_`, `PE_14/E\M\C\_\D\Y\C\S\3\/GPIO7[14]` → `PE_14/_~EMC_DYCS3~_/GPIO7[14]`), with a markup character escaped (`\X`) only where Signex would otherwise read it as markup, so the markup shows exactly the source's characters (#30). One conversion for pin names (sheet and library), net labels, ports, power ports and off-sheet connectors, sheet entries and harness entries, so the ends of a net keep one name; the source keeps `EN` and `E\N\` apart, and so does Signex. A name with no backslash is unchanged; one that would be only spaces is kept as written (`sch.overline_kept`). A name is converted trimmed, its outer spaces kept plain, so ` \E\` and `\E\` are one name. Board net names are written the same way, so the board and the schematic agree; a rule's `InNet` scope still matches the source name. Two source names written as one on a sheet (`N\`, `N\\`, also two harness entries) join nets the source keeps apart (`sch.overline_names_joined`). Sheets converted together as a project are also checked across sheets (#65), on the names that join sheets: power ports and off-sheet connectors, and ports when they are global; a group one sheet holds whole is that sheet's report. With global ports the check also takes each harness port's signals, the port's name and the entry path written (`P` and `A\` against `P` and `A\\`, both `P._~A~_`): Signex joins such signals across sheets by the written path (signex #4374), the source keeps them apart (`sch.overline_names_joined`, detail `harness`: the written port name). Pin numbers, designators, parameters and free text are not touched. **Open:** the source tool's "single backslash" preference (not in the file) is taken as off. |
| Grouped pin numbers (a designator listing pads, `1,10`) | The board gives the pin's net to each pad it lists, and a Signex pin has one number, so the pin is written once per pad, stacked at one point (#30): split at every comma, each part trimmed, empty parts and repeats left out (`A4B9`, with no comma, is one pad). The first pin is drawn as the source shows it, the others are hidden, so the drawn number shows the first pad. Same on a sheet and in a library symbol (`sch.pin_numbers_split`, `symbol.pin_numbers_split`); a pad number another pin of the same unit and mode also has is reported (`sch.pin_number_duplicate`, `symbol.pin_number_duplicate`). The pads-joined-by-copper check takes one pin per pad, as written. A designator of nothing but commas is kept as it is. **Open:** a footprint pad really named with the whole text (`1,10`) is not kept: the writers do not see the footprint's pads. |
| Wire, bus, bus entry, junction | the same object. The source joins a wire's end or bend point, the electrical end of a pin the symbol shows, and a power port's point (power symbol or off-sheet connector) to the middle of any wire it lies on, with or without a junction; Signex joins wires only end to end or at a junction. So each such point with no junction of the source gets one, once (#28; reported as info, `sch.junction_added`). A plain crossing, where neither wire has a point, gets none. A wire end on a crossing gets one, joining all three wires as the source does (detail `crossing`). **Open:** a port (a short wire between its ends in the source) on a crossing is left out: its label anchors to one wire only. |
| Net label | `Label` (net) |
| Power port | Power `Symbol` with `lib_id` `power:<style>` and the net name as value. |
| Off-sheet connector | global `Label` |
| Port | `Label`, hierarchical when the design has sheet symbols, otherwise global. Override with `--ports`. Placed at whichever end of the port something touches, its body over the port's. An end touches a wire end, pin end or harness point within 0.5 mil on each axis, or within 2 mil on a sheet in metric units (`Display_Unit` odd), the source's own match; the label is placed on the point it touched, not the port's computed end, which can carry a fraction (#31). An end within that box of a wire's or harness line's middle, and of no end, is moved onto that line (its nearest point), so the label and the harness bundle meet there. A port that touches nothing, with an end within 10 mil of such a point, is reported (`sch.port_end_unmatched`). **Open:** a port with wires at both ends is one short wire in the source; its label joins one end only. |
| Sheet symbol and entries | `ChildSheet` and `SheetPin`, file name rewritten to the converted `.snxsch` |
| Harness connector, its entries and its type | `HarnessConnector` with `HarnessEntry` rows ("Signal harnesses" below) |
| Signal harness line | `HarnessWire` |
| Harness type of a port or sheet entry | the type of the harness it lies on; a sheet entry's is also stored in `entry_types` |
| `.Harness` files of a project | `harness_definitions` in the `.snxprj` |
| No ERC | no-ERC directive |
| Note | a framed rich text note ("Notes, parameter sets and blankets" below; #78) |
| Parameter set | a Differential Pair or Net Parameters directive at its foot, or its class on a blanket (below; #78) |
| Blanket | a Net Blanket directive (below; #78) |
| Lines, polylines, polygons, rectangles, arcs, ellipses, text | drawings and text notes |
| Sheet parameters | title block (`title`, `rev`, `date`, `company`, …), and the source for parameter references |

**Parameter references.** A text `=Name` or `="Name With Spaces"` shows the
value of the parameter of that name, case ignored. Component texts look at
the component's own parameters first, then (for `Description`) the
component's own description, then the sheet's parameters, then the
project's (#100). For the part's value only (its `Value` and `Comment`),
a component's `Value` is its own, as the source's compiled value: a sheet
or project `Value` never answers it there; the component's other fields
and drawn texts still read the sheet's and the project's. Sheet text looks
at the sheet's and the project's; a library symbol and a library part have
only their own (and their description). A value that is a reference itself
is followed. A reference nothing answers stays as it is written and is reported
(`sch.reference_unresolved`, `symbol.reference_unresolved`,
`part.reference_unresolved`); a title block field that holds one stays empty.
A component `Comment` that refers to `Value` (directly or through a chain)
when nothing it can look up answers that name is the source's "no value yet"
marker: the symbol or part gets no value from it (never the text `=Value`,
the library reference or the description), and it is reported as info,
once per library or sheet naming the symbols or parts
(`symbol.comment_value_unset`, `sch.comment_value_unset`), not as a loss.

**Text on a sheet.**

- *Value.* Signex draws one text beside a part's designator: its value. The
  source often hides `Value` and shows a `Comment` of `=Value`. The value is
  the visible one of the two, and its text takes that one's place, angle and
  font. With both visible or both hidden it is `Value`, else `Comment`. A
  visible `Comment` that says something else than a hidden `Value` becomes
  the part's value, also in the BOM; the hidden value stays in the field
  `SourceValue` (`SourceValue_2` when the part has a field of that name), and
  each such part is reported (`sch.value_from_comment`). A `Comment` that is
  the "no value yet" marker (above) counts as blank when the value is chosen,
  and no `Comment` field is written for it.
- *Parts with several units* get one value, decided over all their units on
  all sheets of the project: a text counts as visible when one unit shows it.
  Units are one part when they have the same designator and library reference
  and different unit numbers. A unit whose own `Value` is another one keeps it
  in `SourceValue` (`sch.unit_value_replaced`). So is a unit reported whose own
  `Comment`, visible or the only value it has, says something else than the
  part's value; its text stays in the field `Comment`. A `.SchDoc` converted
  alone knows only the units on its sheet.
- *Other visible parameters* (a tolerance, a rating) stay in the part's
  fields and are drawn as shown parameter texts (`field_texts`, #105): each
  takes the place, angle, size and justification a designator would take
  (see *Angle*), and its words are the field's value. Hidden parameters
  stay fields only. A sheet with no visible parameter writes no
  `field_texts` and keeps its bytes. A text is drawn only where Signex
  draws that parameter's own words; otherwise it is not drawn and reported
  (`sch.parameter_not_drawn`, the message says why):
  - its reference resolves to nothing;
  - the part keeps no field of that name (a `Comment` that is the value);
  - its name is one Signex answers from the part itself (`Value`,
    `Footprint`, `Datasheet`, `Designator`, `Reference`, in any case) and
    the part shows other words, such as a `Datasheet` while a `HelpURL`
    gave the part its datasheet;
  - the field of that name holds other words, as when two visible records
    share a name (the one whose words the field keeps is drawn) or the
    importer writes the field itself (`DesignItemId`);
  - a text of that name is drawn already: Signex keeps one per name.
  A name is matched in any case, and the text takes the field's stored
  name (`COMMENT` shows the `Comment` field). Also reported:
  - `IsMirrored` is not carried: the text is drawn unmirrored
    (`sch.parameter_mirror_not_carried`).
  `NotAutoPosition` needs nothing: every imported text keeps the place the
  source gives it. The source's name-shown flag is not read: no record we
  hold carries a key for it (a scan of 937 visible parameter records found
  none), so `show_name` is always off and the value alone is drawn. The
  record's keys are read in any case. A text's id is fresh on each import,
  as every sheet object's is.
- *Fonts* (#106). The sheet header's font table gives each `FontID` its
  size, family (`FontName<n>`), bold, italic, underline and rotation, and
  `SystemFont` names the default font (in our sample, the font most texts
  use). A sheet with no `SystemFont`, or one its table lacks, takes font 1
  as the default, as a record without `FontID` takes font 1, and says so
  once (`sch.default_font_assumed`, info); with no font 1 either, the line
  says that no family is carried.
  - Carried as `font_family` when it differs from the default font's
    family (case ignored): a designator, value and shown parameter text,
    a net label, an off-sheet connector, a port, a power port's net name,
    free text, a text frame and a note. A default-family text writes none,
    so a sheet whose texts all use the default family keeps its bytes,
    unless it has a sheet symbol: a sheet symbol's texts carry their
    source size (below), so their font is written whatever the family.
  - Size: from the font for every text above, a port, an off-sheet
    connector and a power port's net name included (#129). A text frame on
    the sheet and in a symbol body takes its font's size.
  - Bold and italic (#129): carried as the text's style on every text
    above (a designator, value, shown parameter text, net label, off-sheet
    connector, port, power port's net name, free text, text frame and
    note). A plain text writes none, so a sheet whose texts are all plain
    keeps its bytes and its format token, unless it has a sheet symbol,
    whose texts carry their source size even when plain (below).
  - Font rotation (#129): on a designator, value, shown parameter text and
    free text, a rotation of whole quarter turns is added to the text's
    orientation before its angle and justification are worked out, as if
    the text were turned that much. The font's rotation is in degrees,
    counter-clockwise, the same sense as the orientation (one quarter turn
    of orientation is a font rotation of 90); no corpus sample has a turned
    font yet. A rotation between
    quarter turns is not folded and is reported. A flag (net label, port,
    off-sheet connector, power port's net name), a text frame and a note
    keep their own turn: their body or box would turn with the text.
  - A symbol body's text keeps its family (as above), bold and italic
    (#135); a body text frame keeps bold and italic and holds no family.
  - A sheet symbol's name, file name (`FontID`) and entries
    (`TextFontID`) keep their font (#135): the family (as above), the
    size, bold and italic. The size is carried for every font the
    sheet's table has, so nearly every sheet with a sheet symbol has a
    sheet symbol font. A font the table lacks gives none, and the text
    keeps the size Signex draws it at.
  - Format tokens: a sheet with a sheet symbol font writes
    `snxsch/1.19`; an embedding save whose body text has a non-default
    family writes `snxsch/1.20`; a project library table with such a body
    makes the project `snxprj/1.10`. Signex builds before these open such
    files read-only.
  - Reported per text (`sch.text_style_not_carried`, detail `kind`,
    `text`, `font`, `lost`): the family on a body text frame (once per
    library body, not per unit or placement); underline on any text; and
    a font rotation that is not folded (above), a sheet symbol's texts
    included. A body text is reported
    with the words it shows (a reference resolved). A hidden designator,
    value, parameter or body text and a power port with its net name
    hidden are not reported; a sheet symbol's name and file name are
    reported as they are, since our records carry no hidden flag for them.
- *Angle.* The source turns text counter-clockwise on the sheet, whatever the
  turn of its part. Signex turns and mirrors a part's text with the part, so
  the angle and justification written for a field or a text in a symbol's
  body undo that. Text covers the source's box in all 8 placements. A part's
  vertical text always reads down in Signex; one that reads up in the source
  covers the same box but reads down. Upside-down text is written upright.

**Notes, parameter sets and blankets (#78).** Format notes:
`docs/FORMAT_NOTES.md`, same title.

- *Note.* A text note at the frame's top, sized to the frame's width, with
  the margin as padding (50 mil when none is stored), the text at the top,
  the font size of its `FontID`. `Alignment` 0 is centred, 1 left and 2
  right; one description of the format numbers 0 left and 1 centre, so
  this is graded M, and a test holds that a stored 1 is left. Signex moves
  a box from its anchor by its alignment, so the anchor is the top's left
  end, middle or right end. A note that clips its text is a fixed box of
  the frame; one that does not is a fixed width whose height grows with the
  text, so nothing it shows is cut off. Its height then comes from the
  text, so its frame can be shorter than the source's (or taller). A plain
  note ignores its frame and
  box, so the note is a rich (Typst) note: its text is escaped for Typst
  (each markup character behind a backslash, each line break a forced
  break, and each space Typst would collapse, a line's leading ones and
  each after the first of a run, a non-breaking space) so it reads as
  written. That escaping is the importer's choice. A tab is a space; a note
  with tabs is reported (`sch.note_tabs`), as tab stops are not kept. The
  frame is a filled box, or a border alone when the note's fill is the
  paper's colour (the sheet's `AreaColor`, white when none is stored: the
  importer's call). A colour that is not the source's default is the
  note's own (#109): a border or text colour other than black (also what
  an absent colour reads as), and on a filled note a fill other than the
  new-note pale yellow (`#FFFF96`). A filled note on the default fill is
  filled with the theme's note fill, and a colour on its default follows
  the theme, so a note on the default colours keeps the sheet's format
  version. A non-blank author is the note's author. Every note is reported
  (`sch.note_not_carried`) for what it still loses: its folded corner and
  shadow always, its collapsed state when collapsed, and its word-wrap
  switch when off, as Signex wraps a note's text in its box.
- *Parameter set.* One directive per set at its foot: a set with
  `ClassName` becomes a Net Parameters directive with that net class, and a
  `DifferentialPairClassName` without a pair becomes its diff-pair class. A
  pair set (`DifferentialPair=True`) becomes a Differential Pair of its
  pair class. The source puts one pair set on each half; Signex lists a
  pair once per directive, so two sets become one, at the positive half's
  set (`_P`, `DP`, `+`), but only when both nets are named (by a net label
  anywhere on the wires that meet the set's wire, or on a junction with
  it) and are the two halves of one pair. The other set is reported
  (`sch.diff_pair_merged`, both places). Any other pair set stays a
  directive of its own, reported (`sch.diff_pair_unmerged`): a pair listed
  twice is harmless, a lost pair is not. Two pair classes that differ keep
  the positive half's (`sch.diff_pair_class_mismatch`, both names); a set
  with none takes the other's. A pair set with a `ClassName` also gives a
  Net Parameters directive. A flag's look is judged once the set's kind
  is known (#102), and each look the source sets away from its default
  that Signex has no home for is reported on a line of its own
  (`sch.directive_look_not_carried`): a direction Signex cannot draw (a
  pair's glyph sits as the source's 0; a set folded into a blanket has no
  flag, so any turn is said), a tiny style on a set that is no pair (Signex
  here has no small flag), a colour other than the source's default red
  only where it has no directive to keep it (a set folded into a blanket's
  class, and the negative half's own colour when a merged pair's two sets
  differ: the one directive keeps the positive half's), and the label of a
  large flag that is no pair when it is
  not the class Signex draws in its place (a `=Name` label reads the
  sheet parameter). A pair set's style and label show nothing in the
  source and are never said. A Net Parameters flag points the set's way
  (#149): the orientation's low two bits, 0 right (the source's default),
  1 up, 2 left, 3 down; up is Signex's default and is not written, any
  other way makes the sheet at least `snxsch/1.15`. A pair set's own
  class flag keeps pointing up, as its glyph is the set's look. A visible
  `DifferentialPairClassName` child of a Net Parameters flag is shown on
  the flag (`show_on_flag`). A `Rule` child (`sch.directive_rule_dropped`),
  a `CompClassName` or a child no directive reads
  (`sch.directive_child_dropped`), and any other visible child's text
  (`sch.directive_text_dropped`) are reported too. A Net Parameters
  directive and a Differential Pair keep the set's own flag colour (#147):
  any colour other than the source's default red (an absent colour reads
  black, a colour too) is the directive's colour; the default red keeps the
  theme's directive colour, so such a sheet is written as before. A sheet
  with a directive in a colour of its own is written as at least
  `snxsch/1.15` (note colours or an author, symbol pictures, text styles
  (`snxsch/1.18`), sheet symbol fonts (`snxsch/1.19`) or body text
  families (`snxsch/1.20`) raise it further).
- *Parameters of other records.* A parameter whose owner keeps none (a
  pin, the sheet record) is reported by the owner's record type
  (`sch.record_dropped`, "parameter of a record of type N"), no longer
  dropped silently. A pin's `PinUniqueId` is its identity in the source,
  as a record's `UniqueID` is: not reported.
- *Blanket.* A Net Blanket over its outline's bounding box: exact for a
  rectangle, reported for any other outline (`sch.blanket_bounding_box`).
  Its outline colour, fill, line style and collapsed state are reported
  (`sch.blanket_style_not_carried`); one with no vertices is not imported
  (`sch.blanket_no_outline`). A `ClassName` set on its outline (on a
  vertex or an edge), and on no wire, gives the blanket its net class and
  is no directive of its own; nothing in the file links them, so it is
  reported as inferred (`sch.blanket_class_inferred`, graded L, with the
  set's place and the blanket's box). A set on a wire, or a second class
  set on a blanket that has a class, stays a Net Parameters directive.
- *In a library symbol* notes, parameter sets and blankets are not
  imported and are reported (`symbol.record_dropped`); a set's parameters
  never become the symbol's.

**Contact connections.** Altium connects objects that merely touch: a
power port dropped on a pin, two pins tip to tip, a label on a pin.
Signex connects only through wires. The converter adds a zero-length wire
at every point where two or more connectable objects meet without a wire,
so connectivity survives and the drawing stays exactly as it was. Signex
joins points by whole micrometres. Two objects at one point can round to two
of them, on a 2.5 mil grid for example; a wire one micrometre long joins those.

**Images (#92).** An embedded image on a sheet becomes a Signex image, and
its picture a file under the project's `assets/images/`, named by the
source file's safe name (at most 48 characters before the hash) and the
start of its content hash (`assets/images/Logo-56afb2229688.png`; the
whole hash where another picture of the project has that name already).
The CLI writes it beside the sheets. A file already there with the same
bytes is kept, still listed in `files` and also in `kept`; one with other
bytes stops the run unless `--force`; an `assets` or `assets/images`
folder that is a symbolic link stops it always. The box, keep aspect and
border are kept. Signex places PNG, JPEG, GIF and SVG: a BMP is written
as a PNG when it is an uncompressed 24- or 32-bit one. Native bytes that
do not read fall back to the stored preview. Each stored picture is read,
checked and hashed once, however many images name it; a document's
pictures may inflate to 64 MiB together. Reported: a linked image
(`sch.image_linked`, the file it names is not read), an image with no
usable picture (`sch.image_dropped`, saying why), one placed from its
stored preview (`sch.image_preview`: a metafile, or native bytes that do
not read), a turned one, placed unturned
(`sch.image_rotation_dropped`), and a bordered one whose border sets a
width or a colour (`sch.image_border_style`, #108): Signex's border is
one line of its own, so the switch is kept and the width and colour are
not; a border at the smallest width in black says nothing.

**Images in parts and library symbols (#108).** An image inside a placed
part becomes a picture of the part's symbol (signex #4367), in library
space: its box turned back about the part's origin, in its unit
(`OwnerPartId`) and drawn when it is in the part's display mode; the
picture turns and flips with the part as Signex draws it. A library
symbol's image becomes a picture of the symbol the same way, in its unit
and body (`OwnerPartDisplayMode` 0 normal, 1 alternate, others not
imported, `symbol.display_mode_dropped`). Their files are named by their
content (`assets/images/<sha256>.<ext>`, as a Signex library and project
store a symbol's picture): under the project root for a part, and under
the library's folder for a library, which the CLI writes beside the
`.snxsym` (listed after it). The same checks and reports apply as for a
sheet image, with detail `part` or `symbol`; a turn of the picture's own
(its orientation other than the part's, or a free angle) is not kept and
is said (`sch.image_rotation_dropped`). **Open:** whether a part's image
is stored turned with the part, and whether a mirrored part draws its
picture flipped in the source; Signex flips it. A sheet with a part
picture is written as `snxsch/1.16` and a symbol file with a picture as
`snxsym/v6`, so builds before those open them read-only or refuse them.
The template's images are its artwork, not imported with the rest of it
(below). `sch::convert`, `library::symbol_file` and
`library::symbols_scoped`, for a caller that writes no image files, leave
the images out and report each (`sch.image_dropped`);
`sch::convert_with_images`, `library::symbol_file_with_images` and a
library build (`libset`, #141) keep them and return the files. A library
build writes each picture once for the whole library, at
`assets/images/<sha256>.<ext>` under the library root beside `symbols/`,
and records it in its report as it does its text files: `--update`
removes a picture it wrote that no symbol file names any more (one a kept
or a user's symbol file still names stays), keeps one edited since, and
refuses to write over a file at that path it did not write.

**Not imported:** the sheet template's artwork (Signex draws its own title
block), rounded-rectangle corner radii (imported square), and alternate
display modes other than the one in use.

### Signal harnesses

- **Connectors.** Every entry stays where its signal wire ends, and the
  harness still leaves at the source's point. Signex spaces entries evenly and
  puts the harness's point in the middle of the side, so a connector with
  uneven gaps, or one whose entries would miss their wires by a micrometre,
  becomes several of the same type (`sch.harness_connector_split`), and where
  the middle is not the source's point a harness wire joins the two. A
  connector without a type text becomes `HARNESS`
  (`sch.harness_type_missing`).
- **Ports.** Signex has no harness type on a port. The port is a label on a
  harness wire, and its type is that of the connectors and sheet entries on
  the same harness. When none of them has it, that is reported
  (`sch.harness_port_type_dropped`). A port that touches a connector directly
  gets a zero-length harness wire to lie on. A port is placed at the end of its
  body that touches something. A location on a wire, at its end or on its
  middle, comes before a harness at the other end. A port that has a harness
  type differs in two ways: a harness that ends at its other end comes before a
  location on the middle of a wire, and it can be placed on the middle of a
  harness line.
- **Between sheets, with sheet symbols.** A harness sheet entry keeps its type
  and joins the port of the same name on the child sheet.
- **Harnesses without a connector.** Signex passes a harness on from a port to
  a sheet entry. It carries nothing between two sheet entries or two ports, or
  from a connector's entry straight to either. The objects are written as
  drawn and each such harness is reported (`sch.harness_not_carried`); a
  connector in the line, added in Signex, joins it.
- **Sides.** The entries of a connector are on the side opposite the one its
  harness leaves at. That has been observed only for a harness leaving right,
  so an entry that touches nothing while a wire ends straight across its
  connector is reported (`sch.harness_entry_side`).
- **Names.** Signex joins the signals of a harness by their entry names with
  dots between. An entry `X.A`, and an entry `A` of a harness under an entry
  `X`, would be one net there, also when one is on a parent sheet and the other
  on its child. When any two harnesses of the project have such names, the entry
  with the dot becomes `X_A` on every sheet, or `X_A_2` when `X_A` is already
  part of a name. Of several entries without a name on one connector the
  first stays so, and the next become `UNNAMED_2`, `UNNAMED_3`. Both are
  reported (`sch.harness_entry_renamed`).
- **Lines over an entry.** A harness line joins an entry only where it ends.
  Signex also joins an entry to a line that runs over it, and takes the line's
  harness for the one the entry carries. Moving the line clear of the entry
  would change the drawing, so it is written as drawn and reported
  (`sch.harness_line_over_entry`); moving it in Signex separates the two.
- **Wires.** The junctions the sheet gets where a wire end, pin or power port
  lies on the middle of a wire (#28, "Wire, bus, bus entry, junction" above)
  are added first, and the entries see them. An entry on the middle of a wire
  gets a junction, since Signex joins an entry only to a wire that ends on it.
  Where wires cross at an entry without a junction, one would join them too,
  and whether the source does is not known. None is written, the entry is
  joined to neither wire, and it is reported with its place
  (`sch.harness_entry_crossing`); a third wire that ends there gets a junction
  (#28), which joins the entry to all of them.
- **Buses.** An entry is one net in Signex, so a bus that ends on an entry
  joins nothing there (`sch.harness_bus_dropped`).
- **Between sheets, flat.** A harness port of a flat design stays a global
  label on its harness wire, and Signex joins every global harness port of the
  same name across the project itself, signal by signal on the entry path
  (`UART.TX` with `UART.TX`; signex #4374), as the source joins ports by name.
  Nothing is added for it: no label on a signal wire, no stub wire, and no net
  label becomes a global one. Each signal keeps the name its net labels give
  it; one with none is named by Signex (`<Type>.<path>`). The board's nets
  keep the names the source board gives them, which the importer does not
  change, so for such a signal the board's net name and the schematic's can
  differ. A port with no
  connector and no typed sheet entry on its harness joins nothing, which
  Signex's own design check reports (`harness_port_unjoined`).
- **Definitions.** The source defines a harness type in a `.Harness` file per
  sheet, Signex once per project. The files the project lists and the one
  beside each sheet are read, then the connectors on the sheets add what the
  files lack. Files that differ on a type are merged
  (`project.harness_definition_merged`). A file larger than 4 MiB is refused
  (`project.harness_file_unreadable`). A `.SchDoc` converted alone has no
  project file to hold definitions; its connectors still carry their types.

## Libraries

A `.SchLib` becomes one `.snxsym` holding every symbol, and a `.PcbLib`
becomes one `.snxfpt` holding every footprint. Both keep the library's own
order and names.

- **Symbols** stay Y up, local to their origin:
  - **Pins:** at their electrical end, facing the body.
  - **Units:** one per Altium part (part -1 is shared).
  - **Fields:** designator and comment, with their positions. The other
    parameters, plus the current footprint model, become schematic
    parameters.
  - **Decorations:** the dot and clock IEEE marks map (outer and inner edge
    slots). Every other IEEE code, in any of the four slots, is reported
    with its code and slot (`symbol.pin_ieee_unmapped`); the file's codes
    for the other marks are not known from any sample, so none is guessed.
  - **Shapes:** a rounded rectangle keeps its corner radius and a cubic
    Bezier is written as a Bezier (symbol format 4).
  - **Texts:** a text and a text frame take the size of their font in the
    library's font table (the `FileHeader` record holds one, as a sheet
    record does; 10 pt when the table has no such font), and its family
    when it is not the library's default font's (#174), which needs symbol
    format 7 (`font_family`). The library's default font is the one its
    header names as `SystemFont`, else font 1; unlike a sheet's
    (`sch.default_font_assumed`), taking font 1 is not reported. A library
    text holds no bold, italic, underline or rotation of its font: each is
    reported per visible text (`sch.text_style_not_carried`, `kind` `symbol
    text` or `symbol text frame`). It keeps no orientation or
    justification either, and is drawn unturned from its location: one line
    per library counts its visible texts turned or justified other than
    left-bottom (`symbol.text_placement_not_carried`, #178). A text frame
    has neither to lose.
- **Footprints** flip to the footprint editor's Y-down frame, so rotations
  negate:
  - **Pads:** each keeps its own rotation. Layers are the named
    tokens of the library format: `Top Layer|Top Solder|Top Paste` for a top
    SMD pad (`Bottom …` for a bottom one; no paste layer for a pad without
    paste, see "Pad paste and paste windows"), `Top Layer|Bottom Layer|Top
    Solder|Bottom Solder` for through-hole, `Top Solder|Bottom Solder` for an
    unplated hole.
  - **Graphics:** overlay goes to silkscreen. Assembly layers go to fab.
  - **Courtyard:** the courtyard layer becomes the courtyard outline. If it
    doesn't close, its bounding box is used, and that is reported. Lines,
    arcs, regions and fills outside the largest closed outline are kept
    as drawings on their own courtyard layer (the footprint's other-layer
    drawings; a region or fill stays filled, an arc whole stays an arc),
    not part of the courtyard outline; on a board the courtyard box
    includes them (#114; see "Other layers"). A circle drawn alone (a
    pin-1 mark) is a drawing, not a second outline; a round loop of
    several arcs or tracks is a second outline.
  - **Layer roles:** the file's `LayerKindMapping` decides each mechanical
    layer's role first, and the layer's name second.
- **Display modes** become body styles: mode 0 is the normal body
  (`body_style` 1), mode 1 the alternate (De Morgan) body (2), an item for no
  particular mode (-1) belongs to both (0). Items of a further mode are
  dropped and reported (`symbol.display_mode_dropped`).
- **Pin decorations:** schematic placement reads only the outside-edge column,
  so the dot (outer) and a lone clock go there. A pin with both keeps the dot
  there and the clock in the inside-edge column, which placement ignores
  (`symbol.pin_decoration_merged`, approximated).
- **Text in cells:** control characters in pin names, numbers and
  descriptions, pad numbers and part names become spaces, and a triple
  apostrophe three typographic quotes, since the writer refuses them
  (`symbol.text_sanitized`, `footprint.text_sanitized`, `part.text_sanitized`).
- **Pads:** an octagonal pad is a custom outline with each corner cut on
  both legs by a quarter of its shorter side, as on a board (the board
  refuses chamfered pads) (`footprint.pad_octagon_custom`). The cut is not
  read from the file (`docs/FORMAT_NOTES.md`, "Pad shapes").
- **Regions and fills:** see "Footprint regions and fills" below.
- **Other layers (signex #3133):** graphics, regions and fills on a
  mechanical layer (`MechanicalN`, 1 to 16, unless its kind or name makes
  it a courtyard, assembly or outline layer), the drill drawing or notes,
  and lines, arcs and text on solder mask or paste, are the footprint's own
  layer graphics (`layer_graphics`) on that board layer, and a placed
  footprint draws them there; a footprint with any is written as
  `snxfpt/1.7`. A region or fill there is a filled polygon. Courtyard
  lines, arcs, regions and fills outside the courtyard outline are kept
  the same way, on their courtyard layer (#114; see "Courtyard" above).
  (A region or fill on solder mask or paste is a paste window or mask
  opening: see "Footprint regions and fills".)
- **Not imported, with its own code:** graphics, regions and fills on a
  layer Signex does not know (a mechanical layer past 16, read as
  `Unmapped<n>`: "no such layer") or on the board outline or its margin
  ("a footprint does not draw the board's edge")
  (`footprint.graphic_layer_unmapped`, the reason in the message). A
  keepout track, arc or text off copper (flagged, or on the keep-out
  layer) is a rule, not a drawing: never drawn, on any layer, and reported
  (`footprint.keepout_line_dropped`). Copper drawn as tracks, arcs or text
  is not dropped: it keeps the footprint from being written (see below).

### Footprint regions and fills

Only what is proven is converted. Anything else is a reason not to write
the footprint at all: it gets one `footprint.not_written` error naming it
and every reason, and the parts that use it are skipped as naming a missing
footprint. A fill is read as the region of its rotated rectangle.

A named outline (`KIND=2`), which the source never draws, is left out and
said (`footprint.region_not_drawn`, info), and a cavity (`KIND=4`), which
Signex has no place for, is left out and reported
(`footprint.cavity_dropped`), as on a board: the footprint is still
written. Either one flagged `ISBOARDCUTOUT` may be a cutout stated oddly
and is confirmed like any other region. Otherwise a region is taken only
if its kind is confirmed (`KIND=0`; a board cutout is `KIND=0` flagged
`ISBOARDCUTOUT`, as real files show it), its outline was read whole (no
corner that is not a number, no data after the corners), and its pad
link, if any, is a record number. Then:

| Source | Signex footprint |
|---|---|
| Board cutout (flagged `ISBOARDCUTOUT`) | A cutout (`cutouts`), through the board (`footprint.cutout`, info, one per cutout). Regions on a mechanical layer named as an outline are graphics like any other on that layer, never cutouts. |
| Copper on top or bottom | Grouped first: regions and fills that overlap or meet edge to edge are one copper group. See below. |
| Silkscreen and fab layers | A filled polygon graphic (polarity and pin-1 marks are kept) |
| Courtyard layer | Part of the courtyard outline |
| Mechanical, drill drawing and notes layers | A filled polygon layer graphic on that layer (#3133) |
| Solder mask and paste layers | Not written: the footprint is refused (a paste window or mask opening, below) |
| Keep-out layer, or flagged a keepout | A keepout region or fill refuses the footprint (below) |
| A layer Signex does not know (`Unmapped<n>`), the board outline or its margin | Dropped like any graphic there (`footprint.graphic_layer_unmapped`, with the reason) |

A copper group touches the pads whose own outline (round ends and corners
included, not the pad's box) it meets on its layer. A region's
`PADINDEX`, which counts every record of the footprint's primitive stream
from 1, must name a pad that region itself touches. Then:

- **One pad number:** a group of one region whose `PADINDEX` names a
  surface pad on its layer that the region covers (no edge of the region
  crossing the pad) becomes that pad's custom outline, in the pad's frame
  (`footprint.region_pad_shape`, approximated: the pad's mask and paste
  openings follow the whole outline). Any other group becomes one pad of
  that number per member, with the member as its outline, on the copper
  layer and its mask, with no paste (`footprint.region_pad_copper`). A
  library pad cannot be copper alone (one listing neither mask nor paste
  gets both when fabricated), so Signex opens the mask over it.
- **Several numbers:** the same, numbered as the first, when every database
  row proves them one net ("Pads joined by copper"); else not written.
- **No pad:** not written (a copper area, which Signex refuses to place).

Not written, each a reason in the footprint's `footprint.not_written` item:
a region of another kind (`KIND=1`, a hole in a pour; any other or no
kind), an outline not read whole, of fewer than 3 or more than 2000
corners, or that cannot be a pad; a footprint whose checks would take more
than a fixed budget of steps (the outline and via tests grow with the
product of their corners; the courtyard is not counted, see
`footprint.courtyard_open_bbox`); a pad
link that is not a record number,
names no pad, or names a pad its region does not touch; copper on an inner
layer or on every layer; copper of no pad, or of pads not proven one net;
keepouts, paste windows and solder mask openings of their own (Signex
refuses to place a footprint that holds any); a pad with neither a mask
opening nor paste; a slot turned other than by a quarter turn (no file read
so far shows which way another angle runs), or a slot on a pad that is
itself turned (whether the slot turns with it is not proven), except a pad
turned exactly half a turn whose copper is not offset from the hole (a
centred slot lies the same after a half turn); data after
the end of the footprint's primitive list, and any record type that is not
read; copper drawn as tracks, arcs or text; a via that does not lie wholly
inside the copper of one pad (a surface pad, or a copper region written as
a pad); a pad mode byte above 2; a hole shape code other than round,
square or slot; and lands a library pad cannot hold: a pad with no hole on
any layer but top or bottom copper, a drilled pad on one layer only, an
unplated hole with copper larger than the hole on any layer (a slot is
measured along its own axis: its length one way, the drill across it), a
square hole (written
round), copper offset from the hole, a per-layer block that does not read
whole, and on a through-hole pad bottom or inner-layer copper of another
size, shape or corner than the top.

Reported and written:

- vias that all lie inside pads, which are not imported
  (`footprint.via_dropped`); each part that uses the footprint says so too
  (`part.footprint_vias_dropped`);
- each pad whose own expansion takes its paste or mask opening away
  (`footprint.pad_paste_removed`, `footprint.pad_mask_removed`, with the
  pad and the value), since the reading of the mode bytes is only partly
  proven (`docs/FORMAT_NOTES.md`); the paste line is info (#152), as the
  pad then lists no paste and opens none placed;
- an unplated hole whose copper has corners reaching outside the hole,
  once per footprint (`footprint.unplated_corners_dropped`): the
  corners past the hole are not written;
- courtyard lines and arcs outside the largest closed courtyard loop (the
  largest closed loop is the outline), kept as drawings on their courtyard
  layer, not part of the courtyard outline (on a board the courtyard box
  includes them) (`footprint.courtyard_lines_drawn`; a circle drawn alone
  counts here, not as a loop). Only lines that reach outside the outline's
  box are said, as only they grow the board's courtyard box: a centre
  cross inside it is drawn and not said, and an arc counts as its whole
  circle, as Signex boxes a courtyard arc by its centre and radius; the
  line width is left out. The line says how far the furthest one reaches
  past the box (#137). Each further closed loop among them is said apart,
  one item each (`footprint.courtyard_second_outline`), on the same rule:
  only when it reaches outside the outline's box, with how far.

A part that names a footprint that was not written is skipped with
`part.footprint_not_written`; it never binds another library's footprint
of the same name. A footprint library whose every footprint is refused
gives no file.

Not read, so neither judged nor carried: whether a pad's mask is tented,
and separate top and bottom mask expansions (their place in the record is
not known).

### Pads joined by copper

A copper region or fill that touches pads of different numbers joins them.
They count as one net only when that holds for every use of the footprint,
which only a database library shows: every row that uses the footprint
(default or alternate) lands each of those pads on a pin of its symbol, and
the pins landing on them are one electrical point (one pin, or pins stacked
at one end in one unit, in each body style). Rows carry no pin map, so pin
`n` lands on pad `n`. Then the copper is written as for one pad number: a
single region naming a surface pad it covers becomes that pad's outline
(`footprint.region_pad_shape`, naming that pad), any other copper a pad
numbered as the first of those pads (in text order) with no paste. The
item `footprint.region_pads_joined` names the footprint, the pads, the pin
and the number of rows. A row that does not land them on one
point, a row whose symbol was not read, a footprint no row uses, and every
footprint of a plain footprint library leave the copper unproven, and the
footprint is not written.

A part placed later whose pins put those pads on different nets gets a
short where the pad overlaps them; the board's rule check reports it.

### Pad paste and paste windows

A surface pad has paste unless its own paste expansion shrinks the opening
to nothing (`docs/FORMAT_NOTES.md`, "Pad mask and paste expansion"); such a
pad lists no paste layer. In the same way a pad whose own solder mask
expansion shrinks its mask opening to nothing lists no mask layer; one left
with neither mask nor paste is not written. The layers, not the per-side
paste flags, say where paste goes: the flags stay on, since a board refuses
a pad with one off. Any other paste or mask expansion of the pad's own is
written as its paste or solder mask margin, and a footprint placed on a
board carries it as the pad's own value (Signex #4295), so it is not
reported (#130). A footprint pad has one solder mask
margin. A surface pad on the bottom takes its separate bottom value (#44)
as its margin; a drilled pad keeps its top value, and its bottom value is
classified as on a board, the source's bottom on its own bottom copper and
the footprint pad on the top size it keeps (`footprint.pad_mask_bottom_lost`,
`footprint.pad_mask_bottom_unheld`; nothing for a tented bottom).

Paste windows (paste regions and fills, as on a thermal pad) keep the
footprint from being written, said so in its `footprint.not_written` item.
They have no form a board places today:

- paste-only pads with no number: a board pad that lists no copper layer
  gets copper on its footprint's side, so each window would become copper;
- one paste opening on the pad, shrunk by a negative paste margin to the
  windows' total area: a board does not take a library pad's paste margin
  (it uses its own rule, so the pad would get full paste), and a custom
  outline's opening keeps the outline whatever the margin.

## PCB

| Altium | Signex |
|---|---|
| Component | `Footprint`, rotation negated for the Y flip. Designator and comment come from its special strings. The footprint's id derives from the component's unique id and the board's document key (row "Ids from source ids"). |
| Dimension | A board dimension in the board's free items (#97), on its layer: the first of `LAYER_V7`, `DIMENSIONLAYER_V7`, `V7_LAYER`, `DIMENSIONLAYER`, `LAYER` that names one, so a dimension on Mechanical 17 and up lands there in either form the format stores (#83); keys that name different layers are said (`pcb.dimension_layer_disagrees`, info), a layer none names is not guessed (`pcb.dimension_dropped`). `MECHANICAL16` beside a layer past 16 is the exact-layer form, not a disagreement, only where `LAYER_V7`, `DIMENSIONLAYER_V7` or `V7_LAYER` names that layer. Mechanical 1 to 32 are `MechanicalN`, past 32 a layer of its own (`layer.mechanical_beyond`), as other board items. A dimension on any other layer than a mechanical one, an overlay or the drill drawing (copper, the multi-layer, the drill guide, a keep-out, mask or paste layer) is never placed as board artwork: it is reported with its layer (`pcb.dimension_dropped`, detail `layer`). A **linear** one along 0/180 degrees is horizontal, along 90/270 vertical, along its own two points or their reverse aligned, its line through the stored text point (`offset`); along another slant it is not held (`pcb.dimension_dropped`). A **radial** one runs from its arc's or pad's centre to its edge toward the leader's kink; a circle whose index does not resolve has no size and is not imported. A measured point with no x or y (a linear one's either point, a radial one's centre where its index does not resolve) is never read as (0, 0): the dimension is reported (`pcb.dimension_dropped`); a radial one's kink with no x or y is passed over for the text point. A `TEXT<n>` place with no x or y is skipped. The reader takes no more references than `REFERENCES_COUNT`, than the record has pairs, or than run up to the first index with neither x nor y. A dimension storage that does not read keeps the board and is reported once ("dimension storage not read", `pcb.dimension_dropped`), as is one cut short by a length past its end or by the reader's limit of 100 000 records, the records before the cut kept (detail `bytes_unread`, `record_limit`). Signex holds no angular, datum, baseline, centre-mark or diameter dimension yet, and the leader's and the older kind's layouts are unknown: each is reported (`pcb.dimension_dropped`), never imported half-drawn. Mapped look: text height, line width (the arrow line width, else the line width), decimals (0 to 6), open arrows (length `ARROWSIZE`, width two thirds of it), text gap, extension gap, overshoot and width, unit (mm, mil, inch), unit shown, prefix and suffix, bold, italic, locked, a manual text place. Lost look is said once per kind per import (`pcb.dimension_look`): another unit, a unit in brackets, a TrueType face (drawn in Signex's sans face), arrows outside, a stored text or value, a text placement Signex has no setting for, turned or mirrored text, a manual text place with no x or y (placed beside the line), a stroke font other than the default (`SANSSERIF`, `SERIF`), a text stroke width (`TEXTLINEWIDTH`, which Signex has no setting for). A radial dimension does not follow its arc after the import (it names no circle), said once per import where its arc or pad resolves. |
| Link to the schematic part | In a project import, a footprint's `schematic_link` (the part's sheet occurrence and the symbols of all its units) comes from the component's saved part path, `SOURCEUNIQUEID`: the sheet-symbol ids from the top sheet down, then the part's own id (#94). It is matched in three passes over the board: the whole path (case ignored); else the part's own id alone; else the saved designator, `SOURCEDESIGNATOR` only (the board's own designator text is no key), never one with `?`. In each pass a key that names several parts binds none, a part two footprints claim binds neither, and a part bound or contested in an earlier pass refuses later claimants: all are `pcb.part_link_ambiguous`. A path that names no part is said (`pcb.part_link_path_broken`), even when a later pass binds the footprint. A repeated sheet (a sheet symbol whose sheet name the source reads as `Repeat(name, from, to)`: keyword case ignored, `0 <= from <= to`) is indexed once per Signex channel when Signex reads the same name as a repeat (`Repeat` case-sensitive, the name an identifier, at most 64 channels) and no other sheet symbol places that sheet under the same repeat name (case ignored): the saved segment is the channel value written right before the sheet symbol's id (`\1KQPLMZRA`), and the link names Signex's channel occurrence, the channel's uuid (as Signex's project walk makes it from the child-sheet id and the channel number) in place of the sheet symbol's step, one step per repeat level. The channel value is the 1-based position in the repeat, or the repeat number itself when the project's `[Design] NewIndexingOfSheetSymbols` is true (missing or not a boolean reads false); for `Repeat(CH, 1, N)` the two agree. A path through a repeat whose channels Signex cannot tell apart (a form only one side reads as a repeat, or two repeats of one name placing one sheet, which share one channel counter) is not bound (`pcb.part_link_channel`); its parts count toward own ids and designators but none is bound. A path with channel-looking segments that names nothing is broken (stale, or saved under the other indexing setting). The board does not record which setting it was synced under, so a path saved under the other setting on a repeat that starts above 1 can name another channel of the same repeat and link there; keep the project's setting as it was when the board was last synced. `CHANNELOFFSET` is not read: what it holds is not established, so it never binds, refuses or orders a link. A component with neither key was never synced (`pcb.part_link_missing`). The units of a multi-unit part (one designator and library part, part count above 1, on one sheet occurrence) are one part. Sheets are walked from each sheet no sheet symbol names (by lower-case file name). An occurrence with no whole path (below a sheet symbol with no id, or a repeat Signex cannot tell apart) still counts toward the own ids and designators, so they stay ambiguous, but none of its parts is bound. Past 100 000 occurrences, 1 000 000 indexed parts, 32 levels, or a sheet that places itself, the index is incomplete: only whole paths bind, and the rest is `pcb.part_link_missing`. The links name the same symbol and child-sheet ids the sheets are written with. A single-file board import sets no links and reports nothing about them. |
| Ids from source ids | A footprint's, a placed symbol's, a power port's and a child sheet's id is a v5 uuid of the document's key and the item's own source id (`UniqueID`, and a symbol's unit), so a re-import of the same document gives the same ids, and so do the sheet instance paths through its child sheets. The key is the document's path relative to the project (`/`-separated, lower case, `.` and `..` resolved), or its file name when it is converted alone: a single-file import of a document at the project's root and a project import agree, but a document in a sub-folder of the project gets other ids when it is converted alone than in its project (`sheets/main.schdoc` against `main.schdoc`). Renaming or moving a document gives new ids. An item with no source id, or one already used in the document, takes an id from its place in the file instead, and the document reports how many did once (`pcb.source_id_fallback`, `sch.source_id_fallback`); a free pad, which has no source id, takes its place in the file. Other items keep fresh ids. |
| Pad | `Pad`. Plated and drilled → thru, unplated → np-thru, otherwise SMD. A pad's turn against its footprint is its own (`rotation`, #3), counted as a footprint text's is: the other way on the board's Y-down frame, and the other way again on a bottom-side part; its sizes by layer stay in the pad's own frame. Rounded-rectangle radius → `roundrect_ratio` = percent / 200, the percent of the face the pad keeps (#54): a surface pad's own face (the bottom one on the bottom), a drilled pad's top; a drilled pad whose bottom corner differs is reported (`pcb.pad_layer_size_dropped`, `shape_differs`). Shape code 4 is a rounded rectangle with its face's percent, else round; code 5, an arc, is reported, naming the shape the pad keeps: that of the face it keeps, a circle or an oval for its size where that face is the arc (`pcb.pad_shape_arc`; a library pad `footprint.pad_shape_arc`). **Open:** the corner indices and the meanings of codes 4 and 5 (`docs/FORMAT_NOTES.md`, "Pad shapes and corners"). A surface pad lists its paste and mask layers unless its own expansion removes that opening, decided as for a library pad ("Pad paste and paste windows"), against its custom outline once a region gives it one (judged against its outline's box, so an opening can be kept where the source has none), and reported. One left with neither lists its copper alone. A drilled pad lists no mask layer, so fabrication opens solder mask on both faces, each grown by its own value (next row); each face on which that value removes the opening is reported (`pcb.pad_mask_removed`, detail `face`). Each face is judged on the imported pad's copper on that face (its per-layer size there, next row). |
| Pad copper sizes by layer | A drilled pad whose bottom size, or whose mid size on a board with inner copper, differs from its top size gets `layer_sizes` in top/middle/bottom form: the top size, the main block's mid size on every inner layer, and the bottom size, turned as the pad's size is. A pad whose layers all take the top size gets none; a 2-layer board has no inner copper, so its mid sizes are not read. A surface pad has copper on one layer and gets none. By the pad's stack mode (#161, `docs/FORMAT_NOTES.md`): a simple pad has its top size on every layer, so it gets none, and a stored mid or bottom size that differs is reported; a top-middle-bottom pad gets its three sizes, said as unproven when they differ (no sample pad of that mode has differing sizes), and with a 0 x 0 mid size has no inner copper: its inner layers take no size and every inner ring is removed (`pcb.pad_no_inner_copper`); Signex removes rings on plated pads only, so an unplated one keeps its inner layers at the top size, reported. A full-stack pad (stack mode 2, #161) on a board with inner copper gets a full list instead: a size on every copper layer of the board, the top and bottom sizes from the main block, Mid 1 the main block's mid size and Mid 2 to Mid 30 the per-layer block's slots, each inner layer by its own mid number, so a stack in another order still gets the right sizes; slots for mid layers the board does not have are not read. On a full-stack pad a zero slot, a plane and a mid layer past Mid 30 have no known size and take the mid size, reported; a plane is not reported when the pad has no land on it (another net's, #181). The slot order is medium-high confidence (`docs/FORMAT_NOTES.md`, "Full stack slots"). A simple or top-middle-bottom pad does not use the slots. A pad whose stack mode is another value, a full-stack pad with no per-layer block, or one whose per-layer block does not read, keeps the mid size on every inner layer, reported. Every listed size, the top one included, must be a positive whole nm: a middle or bottom size the file cannot store takes the top size, and a top size it cannot store leaves the pad one size. A Signex pad has one shape on every layer, the top one: a drilled pad whose bottom copper, or inner copper on a board that has it, has another shape or corner loses it. Each of these is reported pad by pad (`pcb.pad_layer_size_dropped`). |
| Pad mask and paste expansion | A value of the pad's own (mode Manual) becomes the pad's own `mask_expansion` value, a length in mm, also when it removes an opening. Fabrication grows each opening by it (a custom pad's openings, such as an octagon's, are its outline: see "Pad octagon"), so a pad that lists no mask or paste layer (a drilled pad, or a surface pad its own values left with neither) opens nothing where the source opens nothing. A pad that follows the rule (mode 1, or 0, which is read as following the rule) sets none and takes the board's rule. **Open:** that mode 0 follows the rule is assumed, not yet proven from a sample; a board saved with mode-0 pads and its own fab outputs would settle it (`docs/FORMAT_NOTES.md`). Where narrower rules of a kind cover some objects (`pcb.mask_rule_scoped`), or the rules of a kind do not read (`pcb.rules_unread`, or `pcb.mask_rule_unread` for that kind; the saved value is then the only evidence of the rule), a pad in mode 1 instead takes, as its own value, the one the board's rules gave it at the last save (the rule cache, `docs/FORMAT_NOTES.md`), reported once per kind with a count (`pcb.rule_cache_used`); a pad whose saved value is the board's value stays on the rule and is not counted. A pad in mode 0, or in mode 1 with no saved value that reads, has nothing to take and keeps the board's value, which may not be its own; such pads are counted once per kind (`pcb.rule_cache_missing`), also when no pad of the kind took a saved value. A drilled pad has no paste opening, so its paste is left out of both counts. An opening such a saved value takes away is reported as the saved value's (`pcb.pad_paste_removed`, `pcb.pad_mask_removed`, detail `from_rules`). Otherwise the board's value stands, and pads whose saved value differs from it are reported once per kind (`pcb.rule_cache_differs`). A mode byte above 2, which no file read so far shows, is read as following the rule and reported pad by pad (`pcb.pad_mode_unknown`). A free pad holds no own mask or paste value (nor thermal values) in Signex's `[free]` section, so a free pad with a value of its own stays in its own footprint instead of becoming a free pad (`pcb.free_pad_kept_in_holder`, #112). |
| Pad separate bottom mask expansion | A pad on its own mask settings (mode 2) with a separate bottom value (#44, `docs/FORMAT_NOTES.md`, "Pad mask and paste expansion") uses it on its bottom face; under the rule the flag is ignored. A Signex pad has one solder mask value. A surface pad on the bottom has copper there alone and takes the bottom value as its own; a surface pad on top keeps its top value. A drilled pad keeps its top value, and every report of what the board opens (`pcb.pad_mask_removed`, the tenting reports, the octagon faces) is judged on that value. The bottom value only classifies what is lost on the bottom face, the source's bottom judged on its own bottom copper and the board pad on the bottom copper it keeps (the top size where the bottom one cannot be stored, "Pad copper sizes by layer"): the source closes it and the board opens it, or the source opens it and the board closes it (`pcb.pad_mask_bottom_lost`, detail `outcome` `opened` or `closed`); both open but grown by different values (`pcb.pad_mask_bottom_unheld`, `outcome` `grown`; for an octagon, whose opening is its outline, the value is said not carried). Equal values, or both closed, say nothing. A tented bottom opens nothing in the source whatever its value, so it gets no bottom report; a board opening kept there is `pcb.pad_tenting_lost`'s. A library footprint pad is treated the same way: a surface pad on the bottom takes its bottom value as its margin, and a drilled pad's bottom value is classified (`footprint.pad_mask_bottom_lost`, `footprint.pad_mask_bottom_unheld`). A board-wide solder mask rule's own separate bottom value that differs from its top one is not applied and is reported once, counting the pads that follow the rule and have bottom copper (drilled pads and surface pads on the bottom), also under narrower rules or rules that do not read, with why (`pcb.mask_rule_bottom_unheld`). **Open:** the offsets and the rule's own bottom value (`docs/FORMAT_NOTES.md`). |
| Pad mask from the hole | A pad on its own mask settings (mode 2) may measure its solder mask from its hole edge (#47, `docs/FORMAT_NOTES.md`, "Pad mask and paste expansion"): its opening is then a disk of the hole's diameter plus twice its expansion, whatever its copper; under the rule the flag is ignored. A drilled pad with a round hole whose copper is a circle on both faces is held: its one own value becomes `(hole + 2e - d) / 2` for its top copper diameter `d`, so its top copper grows to the top disk. Its bottom face takes the same value: where its disk differs (a separate bottom value, #44, or bottom copper of another size), the bottom opens to another size (`pcb.pad_mask_from_hole`, detail `opened_mm`, `why`) or is open where the source closes it, or the other way round (`pcb.pad_mask_from_hole_lost`); no separate-bottom report is said for it. A face whose disk is of no size closes, reported with the file's value (`pcb.pad_mask_removed`, detail `from_hole`). Every report of a held pad quotes the file's values, not the one value written. Any other pad (no hole, a slot or square hole, or copper that is not round) keeps the opening grown from its copper, reported pad by pad with why and, for a pad with a hole, its top disk's diameter (`pcb.pad_mask_from_hole`). Each face is judged as the source has it on its own copper and as the converted pad has it on the copper it keeps there (a library pad keeps its top size; a board pad its size on that face, the top one where the bottom cannot be stored). A tented face opens nothing in the source, so only its removed mask is said, as for any drilled pad; a face a custom mask shape owns (#45) says nothing here. A library pad says a disk of no size once, with no face, as any drilled library pad does. A library footprint pad takes the same value as its margin (`footprint.pad_mask_from_hole` where it cannot). **Open:** the flag is from one read (`docs/FORMAT_NOTES.md`). |
| Pad drawn openings | A paste or solder mask region with a `PADINDEX` names its pad by record, as a copper region does: the pad's place in the board's pad stream, from 1; 0 is no link (#45). Only a region the board draws (a confirmed kind-0 region of 3 or more corners in a placed footprint, not a keepout or a cutout, whose pad link reads) can be linked, and only when that pad lies under it (its copper and the region meet); one whose pad is not under it stays a drawing, reported once per region (`pcb.opening_region_link_mismatch`). One whose `PADINDEX` names a record no pad of the board has is drawn nowhere by the source and is not imported (`pcb.opening_region_no_pad`); a negative or unreadable one is dropped as any unreadable pad link is. A region without `PADINDEX`, or with 0, stays free. A linked paste region replaces the pad's paste opening on its face: the pad lists no paste layer there and takes -99999 mil as its own paste value, so no rule or expansion applies, and the region stays the footprint's paste drawing; on a tented face the pad lists no mask either, as the source covers it; reported pad by pad (`pcb.pad_paste_drawn`, detail `face`, `had_paste`, `on_copper`: false for a region on the face a surface pad has no copper on, which is kept and reported, and for every drilled pad, which lists no paste). A linked solder mask region with no custom mask shape on its face leaves the mask as computed, reported (`pcb.pad_mask_drawn_unread`). A custom mask shape (`CustomMaskShapes/Data`) replaces a pad's opening on its layer: with a linked region there, the region is the opening (`pcb.pad_paste_drawn`, or `pcb.pad_mask_drawn` for the mask, which then drops the mask layer and closes it); with none, the source opens nothing there, so the pad drops that layer and closes it with its own value (`pcb.pad_mask_shape_no_region`). A drilled pad lists no mask layer: a shape on both faces is held by a value that closes both; one face only is held where the pad's own value closes it anyway, else the board opens it where the source does not (`pcb.pad_mask_shape_open`, `pcb.pad_mask_drawn_open`). A surface pad left listing its copper alone closes both values. The slot's own shape is not drawn. Records that do not read, or name a pad the board does not have, are reported once with a count and leave their pads as they are (`pcb.mask_shapes_unread`). A face drawn here takes no paste removal, no-paste or percent rule, octagon or bottom-value report; tenting follows the openings the pad lists in the end. A face a slot closes with no region drawn opens nothing in Signex either, as each such face is checked on the final pad by the rule the fabrication images read (`pcb.pad_mask_shape_no_region`, info); one Signex would still open is said (`pcb.pad_mask_shape_opened`, #153). **Open:** the stream's layout, the opening region's `PADINDEX` (measured on copper regions, assumed here) and what a solder region does (`docs/FORMAT_NOTES.md`, "Custom mask shapes"). |
| Solder mask and paste expansion rules | The board's value rule (`[board_options.mask_expansion]`): of the enabled rules of each kind whose first scope is `All` (these are one-object rules, so the second scope is ignored), the one with the highest priority (1 is highest); none is no expansion, reported when the board has rules of that kind (`pcb.mask_rule_none`). Where enabled rules of a narrower scope rank above that one (every one, when there is none), reported with a count per kind (`pcb.mask_rule_narrower`), each pad that follows the rules (mode 0 or 1; a drilled pad has no paste) takes the rule that covers it (#50): the rules of the kind (compared trimmed, case-folded) whose `ENABLED` reads true (`TRUE`, `T`, `1`, `YES`, any case; `FALSE`, `F`, `0`, `NO` drop the rule; the priority is the number's integer part, 1 first; the board-wide rule above is chosen by the same reading) are tried by ascending priority, ties in saved order (a rule whose `ENABLED` does not read, or whose `PRIORITY` is missing, not a number or below 1, may apply: it is a skip at its priority, or first when its priority is not known, `pcb.rule_scope_skipped`, reason `field`), and the first whose first scope holds for the pad wins (`docs/FORMAT_NOTES.md`, "Scope expressions"; the second scope is not used). A pad then takes that rule's expansion as its own where it differs from the board's value (`pcb.rule_scope_chosen`, a count per kind), with its tenting (next rows) and paste sizing ("Paste rule: no paste and percent"); a pad no rule covers takes the default, 4 mil for the solder mask and 0 for paste (**Open:** the paste default is not confirmed). The class predicates read the board's classes (#55, `docs/FORMAT_NOTES.md`, "Classes"). A scope that does not parse, uses a name or form outside the supported subset, or reaches a fact the pad cannot answer is skipped, reported once per rule with why (`pcb.rule_scope_skipped`); a skip before the match, or no match after a skip, leaves the pad's rule not known: it takes its saved value (see "Pad mask and paste expansion"), counted per kind (`pcb.mask_rule_scoped`). A pad whose saved value differs from its rule's is counted too (`pcb.rule_cache_differs`). Other objects take the board's value, except vias, which take the solder mask rule that covers them ("Via solder mask tenting"); a narrower rule below the board-wide one never applies. Tenting in the board-wide mask rule is reported (`pcb.mask_rule_tenting`): pads that follow the rule take it where it is the rule that covers them (next row), vias that follow the rules take their covering rule's ("Via solder mask tenting"), other objects do not; a value that does not read (`pcb.mask_rule_unread`) and a rules stream that does not read whole (`pcb.rules_unread`: the stream does not read, or ends in a record that does not; the board still converts) are reported, and pads in mode 1 then take their saved values (for the kind whose value does not read, or for both kinds when the stream does not read whole). Layout: `docs/FORMAT_NOTES.md`, "Design rules". |
| Paste rule: no paste and percent | The board-wide paste rule (previous row) can also give no paste or size by percent (#43). It gives no paste when `USEPASTE` is false, when its `EXPANSION` is at or below -1000 mm (both no-paste values, -99999 mil and -1000 mm), or when its `PERCENT` is -100 or less: each surface pad that follows it (paste mode other than 2) takes -99999 mil as its own value, lists no paste layer, and is reported as the rule's (`pcb.pad_paste_removed`, `from_paste_rule`); the board's paste value is then no expansion, never the no-paste value. A `PERCENT` that reads sizes each such pad's opening to `1 + p / 100` times its copper's area: the growth on each axis is the root of the shape's equation (rectangle, oval or circle, octagon cut as "Pad octagon", rectangle with rounded corners), halved and rounded to the file's unit (1/10000 mil, ties to even) on each side from copper sizes already at 10 nm, and becomes the pad's own paste value, a length in mm at 10 nm. A shrink whose written value (rounded) takes half the shorter side closes the opening as no paste does: it is decided on the source shape before the openings are reported, so the tenting reports see it, and the pad takes -99999 mil as its own value. A pad of its own outline (a region shaped it) keeps its outline as its opening in Signex, so it takes no value and the whole percent is lost, reported (`pcb.paste_percent_not_carried`); a board octagon takes the value, which `pcb.pad_octagon_opening` reports as not carried. Signex's percent value grows each axis by a share, not the area, so it is not used. A percent rule without an `EXPANSION` has the board value 0. A pad's saved paste value (mode 1) that differs from what the rule gives it now is reported once (`pcb.paste_rule_cache_differs`). A `USEPASTE` or `PERCENT` that does not read is reported and read as not set (`pcb.paste_rule_field_unread`). The board-wide rule applies where it is the one that covers the pads; with narrower paste rules, each pad's no-paste or percent comes from the rule that covers it (#50, previous row). With rules that do not read, or for a pad whose rule is not known, the pads keep their saved or the board's value (previous row), reported once where it can matter, counting those pads (`pcb.paste_rule_unused`). A rule with none of these fields converts as before. **Open:** the field names, the -1000 mm threshold, the rounding and the pads of their own outline (`docs/FORMAT_NOTES.md`, "Design rules"). |
| Pad solder mask tenting | A tented pad face (covered by solder mask) opens no mask (#41). A pad on its own mask settings (mask mode 2) is tented by its own bits (`docs/FORMAT_NOTES.md`, "Pad flags"). A pad that follows the rule (mask mode 0 or 1, or any other) takes, for each face, the tenting the board-wide solder mask rule (previous row) saved for it, and its own bit for a face the rule saved none for; the rule's bottom face copies its top unless the rule keeps a separate bottom value (`docs/FORMAT_NOTES.md`, "Design rules"). Where narrower mask rules apply, a following pad takes the tenting of the rule that covers it (#50, previous rows; the default leaves its own bits), and a tenting field of that rule that does not read is reported once per rule (`pcb.mask_rule_tenting_unread`, detail `scoped_rule`). Where the rule that covers a pad is not known (its narrower rule is not known, `pcb.mask_rule_scoped`, or the rules stream does not read whole, `pcb.rules_unread`), a following pad keeps its own bits instead, reported once with a count of those pads where tenting can matter (`pcb.rule_tenting_unused`: with rules that do not read, whenever a pad follows the rule; with narrower rules, when an enabled mask rule saved tenting on either face or has a tenting field that does not read, the board-wide rule's tenting would change such a pad, or such a pad has a tent bit set). When only the board-wide rule's value does not read (`pcb.mask_rule_unread`), that rule is still the one that covers the pads, so its tenting is given to them. A tenting field that is empty saves none; one that is not a boolean saves none and is reported (`pcb.mask_rule_tenting_unread`). A tented surface pad lists no mask layer on its copper's face, beside its paste layer, also when a linked region shapes it. A Signex pad has no other way to close one face: a drilled pad lists no mask layer, so fabrication opens both faces, and a surface pad whose paste opening is removed would list its copper alone, which opens both; each such tented face keeps its opening and is reported (`pcb.pad_tenting_lost`). An untented pad converts as before. |
| Pad octagon | An octagonal pad (#42) becomes a custom outline in the pad's frame: its box with each corner cut at 45 degrees, both legs a quarter of its shorter side (`min(w, h) / 4`), the same cut as a library pad's; reported (`pcb.pad_octagon_custom`). Signex has no chamfered pad shape the board accepts. A custom pad's solder mask and paste openings are its copper outline: the source's opening, the box grown by the expansion `e` and cut again from its own sides (`min(w + 2e, h + 2e) / 4`), is not carried, so a nonzero resolved expansion that keeps an opening is reported once per pad, opening and face (`pcb.pad_octagon_opening`): a surface pad's face when it lists that layer; each face of a drilled pad whose solder mask its own value does not close on that face's copper. A tented face (a drilled pad's, or a surface pad's whose paste is removed) keeps its solder mask opening only because the board cannot close it, so it is reported only as `pcb.pad_tenting_lost` ("Pad solder mask tenting"). One that closes the opening (`w + 2e <= 0` or `h + 2e <= 0`) removes it as for any pad (`pcb.pad_mask_removed`, `pcb.pad_paste_removed`) and says nothing more. A custom pad has one outline on every layer: a drilled octagon with per-layer sizes keeps them (`layer_sizes`, "Pad copper sizes by layer"), but its copper is the top size's octagon on every layer, reported (`pcb.pad_octagon_layer_shape`). A size that gives no outline the board can hold (a side of zero) keeps the pad a rectangle, reported (`pcb.pad_octagon_rect`), so the board still saves. A region linked to the pad replaces the octagon as for any pad, and the octagon codes are then not said. **Open:** the cut and the outline of a pad with per-layer sizes (`docs/FORMAT_NOTES.md`, "Pad shapes"). |
| Region in a placed footprint | Its kind decides (#58): `KIND=0` is a plain region (rows below), `ISBOARDCUTOUT` on kind 0 or 1 a board cutout, kind 1 a polygon cutout, kind 2 a named outline, kind 4 a cavity. One that imports anything must have its outline read whole (no holes, no data after the corners), and a plain one's pad link, if any, must be a record number. Kind 3, any other or none stated, and any other refusal is reported, not imported, with the reason (`pcb.footprint_region_dropped`). A component index past the board's list is no owner: the region is a free one. `ISBOARDCUTOUT` on kind 2, 3 or 4 (or no kind) may be a board cutout the file states oddly, so it is reported, not imported, rather than read by its kind. A free region off copper has its kind read the same way (a missing `KIND` is no kind); free copper keeps a missing `KIND` as 0. |
| Board cutout in a placed footprint | One of the footprint's own cutouts (`cutouts`), in its frame, through, with no edge radius: it moves with the part (`pcb.footprint_cutout`, info) |
| Region linked to a pad (`PADINDEX`) in a placed footprint, on top or bottom copper | The custom outline (`custom`) of a surface pad of its component on its layer that it covers, in the pad's frame (reported). The pad its `PADINDEX` names by record (pad records counted from 1, #48) is taken when it is such a pad: of the same component, a surface pad on the region's layer that the region covers; otherwise the pad is found by place, and a region over no pad or several pads is reported, not imported. Those checks and the place search guard a wrong reading. **Open:** the record count is measured on one board, on free regions only (`docs/FORMAT_NOTES.md`, "Copper regions linked to a pad"). |
| Region linked to a pad (`PADINDEX`) in no component, on top or bottom copper | A confirmed kind-0 region gives the pad its `PADINDEX` names by record its custom outline, as in a placed footprint (#48): the pad must be a surface pad on the region's layer that the region covers, and its openings are decided again against the outline (`pcb.region_pad_shape`). Otherwise (no pad has that record, the pad is drilled or on the other layer, the region does not cover it, the pad already has a custom outline, so a pad is never shaped twice, or the outline cannot be a pad's), or with a `PADINDEX` that is not a record number, the region is board copper as before, reported with why (`pcb.free_region_pad_not_shaped`). **Open:** the record count is measured on one board (`docs/FORMAT_NOTES.md`). |
| Plain region in a placed footprint on a layer that is not copper (mask, paste, silkscreen, fab, courtyard, mechanical, ...), fill of a placed footprint on such a layer | A filled `poly` footprint drawing (`fill = "solid"`): it moves with the part |
| Copper region in a placed footprint, not linked to a pad, on a layer that is not a plane; fill of a placed footprint on copper | When its outline is a simple polygon: a filled `poly` footprint drawing on its copper layer, the footprint's copper, when Signex gives that drawing the region's own net. Signex gives a footprint copper drawing the net of the footprint's own pads with a net and copper on its layer that it touches, and none when it touches none, so that holds when all such pads it touches are on its net, or it has no net and touches none (#58). A pad's copper is its own on that layer: on an inner layer its mid size, which every inner layer of the board pad takes. A pad a linked region shaped is touched on the custom outline it gets, as Signex has it (#61), whatever order the regions are read in: the footprint's copper is decided once every pad has its shape. So copper with no net that meets a shaped pad would take its net, and stays board copper. Otherwise solid board copper on its net, which does not move with the footprint (`pcb.footprint_region_zone`, `pcb.footprint_fill_zone`, detail `reason`). A region whose outline is not a simple polygon (#63) is read on its board corners as stored (whole nm): corners stored as one point become one, and corners on the line through their neighbours are dropped, a zero-width spike at any angle included, which changes the copper by less than the board stores. What still crosses or touches itself is cut into simple loops at each crossing and each point it passes twice (a corner on another corner or on an edge). Where no part of the outline is wound twice, as in a figure eight or a chain of lobes, every fill rule gives the same copper: each loop goes through the rule above on its own, drawing or board copper (`pcb.footprint_region_split`, info, detail `pieces`, `corners_dropped`: corners merged or on a line). An outline wound twice somewhere (curling over itself, a star drawn in one stroke), one that runs back along itself, and one whose loops are not copper as they stand (a hole, or loops that would fill a face the outline does not wind) are reported, not imported: by the middle of every loop edge the outline must wind once just inside and not at all just outside. **Open:** which part of an outline that curls over itself the source fills is not known (its fill rule), so that copper is dropped; the conversion's choice. |
| Polygon cutout (kind 1, not a board cutout) | On a copper layer that is not a plane: a pour cutout on that layer (`[[pour_cutouts]]`, no net; the pours there leave it empty); on the multi-layer, one on each copper layer of the stack that is not a plane. One in a placed footprint is a board pour cutout that does not move with the part (`pcb.footprint_pour_cutout_board`). On a plane: reported, not imported. On a layer that is not copper the source draws nothing: not imported (`pcb.region_not_drawn`, info). **Open** (the conversion's choices, #58): one on a plane is reported as a footprint region (`pcb.footprint_region_dropped`) when a placed footprint owns it, else `pcb.region_cutout_dropped`; what the source does on a plane is not known. A free one whose outline was not read whole is not imported (it would cut more than the source does). |
| Named outline (kind 2), cavity (kind 4) | Not imported. A named outline is never drawn by the source (`pcb.region_not_drawn`, info); a cavity has no place in Signex (reported, dropped) |
| Copper layers | The board's stack top to bottom: `TopCopper`, `Inner1Copper` .. in stack order (mid layers and internal planes alike), `BottomCopper`; planes are typed `plane`. The stack comes from the newest of the header's row families (V9, V8, then the legacy chain; `docs/FORMAT_NOTES.md`, "Layer stack"), so Mid 31 and up and Plane 17 and up in V9/V8 rows are stack layers like any other (#86). Its family and copper count are said (`pcb.stack_read`), as is an older family that lists other copper or a gap in the rows (`pcb.stack_note`); a legacy chain that loops, or a stack that does not run from Top to Bottom, is refused (`pcb.stack_refused`): the board is read as two layers, and its internal planes are not poured, each reported (`pcb.plane_not_poured`). Where the rows give copper and dielectric thickness, and every gap between two copper rows has a dielectric with a height read (in mil, mm, um or in) above 0, the board's stack (`[stackup]`) holds them; otherwise the board keeps the default thickness and no stack, and says why (`pcb.stack_note`). The stack holds: copper thickness and weight, dielectric thickness, constant and material, solder mask thickness and constant, with overlay and paste rows as Signex's defaults; the board's thickness is the stack's total. A plane past 16 has no net row, so its pour has no net (reported). A board of more than 32 copper layers is refused as a whole (the convert error names the copper count and the limit): its rows are read in full and never cut down to 32, so no copper is moved onto another layer (#86). A mid or plane layer outside the stack is `Unmapped<n>` (reported); only a library, which has no stack, names a mid layer `Inner<n>Copper` by its number. |
| Internal plane | A pour (`fill_type = "pour"`) over the board outline, pulled back from the edge by `PLANEnPULLBACK`, on the plane's net (`PLANEnNETNAME`). The pullback holds at the outline's inner corners too, rounded there (#3; where that cut cannot be made, because it would split the pour or the outline is narrower there than twice the pullback, that corner alone stays beveled, a little closer, reported per corner `pcb.pullback_corner_beveled`), and around every footprint's through cutout: the cutout, grown by the pullback with round corners, is a hole in the pour, or a keepout on the plane where it cannot be one (as a void, below); a plane with no net is written without one (reported). Split lines on a plane are reported, not imported: a split plane is one pour on its plane net, and the plane areas of its other nets are lost (reported). |
| Fill or free region on an internal plane | A void in the plane's pour: a hole in it (`holes`) when it lies strictly inside the pour, apart from its other holes, as Signex holds holes (#3). One that reaches the pour's edge or meets another hole is a keepout zone on that plane instead (reported, `pcb.plane_void_keepout`, detail `kind` `void`), as is one on a plane that has no pour (the board has no outline), and one on a plane outside the stack, a keepout on `Unmapped<n>`, reported the same way. A void region's holes (#34) are islands of plane inside the void (#185): where the void is a hole in the plane's pour, each hole Signex would cut from the void (strictly inside it, apart from its other holes) is a pour of its own on the plane, over the hole, with the plane pour's net, clearance and relief. The voids with holes are cut first, the larger first, so a void inside another's hole is a keepout inside its island whichever the file lists first. A hole that crosses or touches the void's outline, meets another hole or crosses itself is not drawn, and neither are the islands of a void that is a keepout or whose holes did not read: reported once per void (`pcb.plane_void_islands_dropped`, detail `reasons`). A void whose outline has a corner that is no number cuts along the corners that read, reported (`pcb.region_outline_unread`, kind `plane_void`). |
| Fill on the multi-layer, free or of a placed footprint (not a keepout) | The same fill on every signal layer of the stack (top, each mid layer, bottom), never on an internal plane (#34): each is placed as a fill on that layer is, free copper as solid copper on the fill's net, a footprint's by the footprint copper rule; each layer's copy is its own zone (or drawing). One with no width or height draws nothing. Its mask record opens no solder mask or paste, as only copper on the top or bottom layer itself opens. Reported once per board as approximated (`pcb.multilayer_fill_copper`, detail `fills`, `in_footprint`, `layers`): the source's plane films, its mask and paste films for such a fill, and substacks of a rigid-flex board are not checked. A board with no signal layer to name drops it, reported (`pcb.multilayer_fill_dropped`). |
| Track, arc, text or polygon pour on the multi-layer, free or of a placed footprint (not a keepout; not a placed footprint's designator or comment string, nor an empty text) | Not imported, reported (`pcb.multilayer_item_dropped`, detail `kind`: `track`, `arc`, `text` or `pour`, and `in_footprint`; a pour is always free, so `false`), as fills there are (#68): written on the multi-layer's token it would be top copper alone. A keepout there keeps its own path: a keepout of every copper layer (#73, keepout rows); an empty text there draws nothing and is dropped without a report. **Open:** which copper layers such an item means is not known. |
| Track on copper | `Segment`. Tracks on other layers (not the multi-layer, row above) become board or footprint graphics. |
| Arc on copper, free or of a placed footprint | A board arc (`TrackArc` in `free.arcs`) of its net and width, through the source arc's start, middle and end in the Y-down frame (#76); a full circle is two half arcs. A bottom-side part's copper arc is placed where the source has it, as its tracks are. Points are rounded to the importer's 10 nm. A nearly full arc whose ends are one point after that rounding, while its middle is not, is two halves of its sweep, as a full circle is. An arc with no radius, one with two of its points one after the rounding or all three on a line (`zero_sweep`), or one on a layer Signex does not have is cut into straight segments, 10° per chord, instead, and reported with the reason (`pcb.copper_arc_flattened`). The board's track-end check counts an arc's two ends as track ends. A library footprint's copper arc is still refused, as its copper tracks are. Other arcs become graphics. |
| Via | `Via`. Blind or buried when it does not span top to bottom. A via with an end on the placeholder byte of Mid 30 or Plane 16 is resolved through the board's drill pairs (#86): when exactly one pair fits, and the stack does not also hold the layer the byte names (Mid 30, Plane 16), it takes that pair's span (`pcb.via_span_provisional`); when two or more readings fit (pairs, or a pair and the byte's own layer) it keeps its bytes and is reported (`pcb.via_span_ambiguous`), so it is never moved off a layer it may really be on. Removed rings: see "Removed pad and via rings" below. |
| Via solder mask tenting | Each via side's tenting and expansion become the Signex via's own (`attributes.top`, `attributes.bottom`), side by side (#169, `docs/FORMAT_NOTES.md`, "Via mask and tenting"). A tented side opens no mask whatever its expansion. A via on its own mask settings (mode 2) is tented by its own bits (0x20 top, 0x40 bottom) and keeps its own expansion on each side as a manual value: the top one, and on the bottom the separate bottom value where the record keeps one, else the top one; its hole-edge flag becomes `from_hole_edge`. A via that follows the rules (mode 0 or 1; any other mode byte too, reported via by via, `pcb.via_mask_mode_unknown`, with no saved value) takes the solder mask rule that covers it, chosen as for a pad ("Solder mask and paste expansion rules", with `IsVia` true and no pad class): for each side the tenting the rule saved, its own bit where it saved none (the rule's bottom copies its top unless the rule keeps a separate bottom value), and the rule's expansion, its separate bottom value on the bottom; a value equal to the board's stays on the rule, another becomes the via's own. Where no rule covers the via, a nonzero "tenting follows rule" byte opens both sides at the 4 mil default; byte 0 leaves the via its own bits, side by side, with the 4 mil default on both sides too, its saved values being only a cache (#196). Where the rule that covers it is not known because a rule before the match is skipped, the via keeps its own bits and saved values, reported via by via (`pcb.via_mask_rule_unknown`, `why` `undecided`); where the rules stream does not read whole, the same, said once with a count of those vias (`why` `unread`). Where the covering rule's expansion does not read, the via takes the rule's tenting and keeps its saved values (`value_unread`); where its separate bottom value does not read, the bottom keeps the saved bottom value (`bottom_unread`); where its tenting field does not read, the via keeps its own bit on the sides that field would set (`tenting_unread`); each via by via, naming the rule. A record that ends before the top expansion saves no value: where that value would be used, such a side stays on the board's rule (where no rule covers the via it takes the 4 mil default, above). Vias that follow the rules but saved another expansion than the one they take are counted once for the board (`pcb.via_mask_cache_differs`, info); the output does not change. The hole-edge flag is carried only for a via on its own settings; a via that follows the rules with the flag set drops it, reported via by via (`pcb.via_mask_from_hole_dropped`). A blind or buried via opens no mask on a side whose outer layer it does not reach: that side is written tented. Signex reads a via side with no tenting cell as covered (signex #4469), so each open side is written open (`false` in the via's `tented_top` or `tented_bottom` cell) and a tented side writes nothing; a via the source leaves open is never read back covered. A via with no tent bit, mode 0 or 1, a saved value equal to the board's and no rule that tents converts open on both sides, as before. **Open:** the rule-mode reading and mode byte 0 (`docs/FORMAT_NOTES.md`). |
| Polygon pour (not on the multi-layer, row above) | A pour (`fill_type = "pour"`) with the polygon's outline and net, holding the fill the source file stored for it (next row but one) until it is poured again in Signex. Altium pours the lowest `POURINDEX` first, Signex fills the highest priority first, so priority = the board's last pour index − `POURINDEX`. Clearance and relief come from the board's rules (#123, see "Pour rules" below); with no rule the clearance defers to the board's. Island removal (#3): `remove_dead_islands` from `REMOVEDEAD` (on unless set off; off for a pour with no net), `min_island_area` from `AREATHRESHOLD` (internal units squared, ×6.4516e-12 for mm²; 2500 mil² when absent) when `REMOVEISLANDSBYAREA` is on, as it is unless set off, else 0. An `AREATHRESHOLD` that is no number takes the default, reported (`pcb.pour_island_area_unread`). Both measure an island inside its outer contour, holes not subtracted (signex #4322), so the limit is carried as set. Narrow-neck removal (#110): `neck_width` from `NECKWIDTHTHRESHOLD` (a length such as `5mil`; 5 mil when absent) when `REMOVENECKS` is on, as it is unless set off, else 0; Signex, like the source, cuts necks before it removes islands (signex #4371). A board with a pour whose neck width is above 0 is written as `snxpcb/1.25`; since neck removal is on by default, that is nearly every board with a pour. A neck width that is no length, or below 0, takes the default, reported (`pcb.pour_neck_width_unread`). **Known gap:** Signex keeps an island that only touches copper of its net at a point, where the source needs more than 1 nm² of overlap; a board with a pour that removes dead copper says so once (`pcb.pour_dead_copper_touch`). |
| Shelved polygon pour (`SHELVED=TRUE`) | A shelved Signex pour (`shelved`, #193): its outline and settings stay, and it holds no copper and clears nothing, as the source draws none for it. Its stored fill is carried as any pour's (next row); Signex keeps it while the pour is shelved and draws none of it. |
| A pour's stored fill (#193) | The copper the source file last poured for the pour: its saved region pieces, each an outline and its holes, on the pour's layer, written as the pour's `source_fill` (Signex #4540), so a board with one is written as `snxpcb/1.30`. Signex draws, exports and checks that copper as stored and pours nothing at open; a Repour, or an edit that reaches the pour, fills it in Signex and drops the stored copper. Which saved pieces count follows the twin rule (`docs/FORMAT_NOTES.md`, "Shape-based regions"): a straight-segment `Regions6` record counts unless it says `ISSHAPEBASED=TRUE` on a board that has shape-based records. A piece linked to the pour on another layer is not its fill (it stays free copper, `pcb.pour_piece_kept`). `COPPERINVALIDATE` (the pour changed after its fill was saved) is read and changes nothing: the stored fill is carried either way, as the source's outputs draw it. A pour is carried whole or not at all. It gets no stored fill, and Signex pours it at open, when no saved piece names it; when it is hatched or outline-only (its pieces are tracks and arcs); when a piece of it counts as a shape-based record (corners that may be arcs, not read as a fill yet), or the twin rule leaves one of its `Regions6` pieces out (that twin is not read as a fill either); when the shape-based stream did not read to its end, as its unread tail may hold a piece of the pour; or when a piece did not read whole, is not a copper region (`KIND` other than 0, or `ISBOARDCUTOUT`), or states a net other than the pour's (a piece that states none, as every piece in the files seen does, takes the pour's). One line per board counts them (`pcb.pour_fill_not_carried`). |
| A pour's own region, track or arc: its polygon link names a pour the import made, it sits on that pour's layer, and that layer is copper (not a keepout; a track or arc on an internal plane is that plane's split line instead, below) | Not imported as free copper, without a report: it is the source's saved fill of the pour (#195). A solid pour's region pieces become its stored fill (#193, the row "A pour's stored fill" above); a hatched pour's grid of tracks and arcs is left out, and Signex fills that pour again. Any other link keeps the primitive on its own path, as copper, a drawing or a plane's split line. A link past the board's polygons, or to one not imported as a pour (fewer than three corners, or on the multi-layer), and a link to a pour on another layer are reported (`pcb.pour_piece_kept`, detail `kind`: `region`, `track` or `arc`, `reason`: `no_pour` or `other_layer`), as the source keeps such a piece where it was saved. A link of `0xFFFE` marks a piece of an internal plane's outline, not of a signal pour, and is not reported. **Open:** a `0xFFFE` track or arc on an internal plane is taken for a split line, which marks the plane split; no board seen holds one. |
| Fill on copper, free copper region | Solid copper (`fill_type = "solid"`). A free copper region's holes, read after its outline (#34; `docs/FORMAT_NOTES.md`), are the zone's `holes`: the copper is the outline less them. A hole whose corners all lie on one line within one unit of the file (fewer than 3 corners, or the nearly coincident corners pours save) cuts nothing and is left out; a ring stored as several identical laps is taken once; a ring that crosses itself is kept. A hole Signex does not cut is reported once per region (`pcb.region_holes_not_cut`, detail `reasons`, one per hole): one that crosses or touches the outline (`crosses_outline`), another hole (`overlaps`) or itself (`self_crosses`) leaves copper there; one wholly outside the outline (`outside`) cuts nothing in Signex, and what the source makes of it is not known. Holes that do not read (cut short, or a corner that is no number) leave the region solid copper over its outline, reported the same way (`unread`). An outline corner that is no number is left out and reported (`pcb.region_outline_unread`, also for a keepout region); the region's openings are then not drawn. Bytes after the last hole, of unknown meaning, are not read and leave the holes kept; they are counted once per board (`pcb.region_trailing_bytes`). A record whose outline fits the shape-based twin's 37-byte corners to its end, and the 16-byte ones not, is a region not read whole. A footprint's region with holes is still not carried, nor a plain region off copper with holes: Signex drawings hold no holes. |
| Fill on another layer, outside a footprint | A filled `poly` board drawing (`filled`, signex #4324, #113): a mask or paste opening, a silkscreen block; the board is written as `snxpcb/1.23`. On a layer Signex draws as lines only (the board outline, its margin) an outline, reported (`pcb.board_fill_outline`) |
| Keepout lines and arcs | A keepout line keeps copper clear along the line only: each track becomes a thin keepout zone at the line's width with round ends, on the layers a keepout region would use, and each arc one zone per layer, the band at its width about the arc with round ends, its edges drawn just outside the true arcs so the whole width is kept clear (#3); a full circle is two overlapping half rings (kept so, though a Signex keepout zone may now hold holes), or a disk when the width reaches the centre; an item where the two halves overlap (one 10 degree step at each seam) meets two keepouts, one per half, and can be flagged twice. An arc wider than its radius, or whose ends would meet, is one thin keepout per 10 degree chord instead. A closed loop of keepout lines keeps its inside free. A line with no width is reported, not imported. |
| Keepout fill or region (flagged keepout, or on the keep-out layer, also inside a footprint) | Keepout zones (`fill_type = "keepout"`): one per copper layer for the keep-out layer and for the multi-layer, which the source keeps clear on all copper (#73), else on the item's own copper layer; on any other layer not imported (`pcb.keepout_non_copper`). Each keeps out what the item's restriction mask keeps out (#3: a track's, arc's or fill's binary field, a region's `KEEPOUTRESTRICTIONS` property; all five when the record has none; #148, #151): vias (0x01) as `no_vias`, tracks (0x02) as `no_routing`, copper areas (0x04: pours, regions, fills) as `no_pours`, SMD pads (0x08) as `no_smd_pads`, through-hole pads (0x10) as `no_th_pads`; all five, or a keep-out layer item not flagged a keepout, is a keepout of all copper, stored as no set of kinds. A mask with no known bit (0, or unknown bits only), whose meaning is not known, is taken as all copper (`pcb.keepout_restrictions_merged`); bits above 0x1F are not kept (`pcb.keepout_bits_unknown` for a board keepout, `pcb.footprint_keepout_bits_unknown` for a footprint's own). A board keepout zone with a partial set makes the board written as `snxpcb/1.28`. A placed component's keepout (fill, region, line or arc) is the footprint's own keepout (#148): its outlines in the footprint's frame, so it moves, turns and flips with the part, on the same copper, keeping its mask as above. Each is said once per source item (`pcb.footprint_keepout`, info). A footprint whose own pads lie inside its own keepout of their kind, which Signex's check flags, is said once with those pads (`pcb.footprint_keepout_own_pads`, #151); the design is written as the source has it. A board with a footprint keepout is written as `snxpcb/1.28`, which a Signex build before footprint keepouts opens read-only. A component's keepout whose layers are not all board layers stays a board keepout that does not move with the footprint (`pcb.footprint_keepout_moved`). A keepout region's holes (#34) are the board keepout zones' `holes`: copper may go inside them. A hole Signex does not cut keeps copper out there, reported as for copper (`pcb.region_holes_not_cut`, detail `kind` `keepout`). A footprint's own keepout holds no holes: the holes of a region that becomes one keep copper out, reported the same way (`kind` `footprint_keepout`). |
| Free plain region on a layer that is not copper | As a fill there: a filled `poly` board drawing, an outline only on the board outline or margin layer (reported). One whose outline was not read whole (holes among them) is reported, not imported. |
| Region with fewer than 3 points, a free board cutout (the import writes no board sketch yet), a footprint region on a plane or the multi-layer, any other region not imported | Reported, not imported, with the reason (`reason`). **Open** (the conversion's choice, #58): a plain region on the multi-layer, free or owned, stays dropped. |
| Arc on another layer, outside a footprint | A board arc from start to end with the angle rising in the Y-down board frame, so start and end swap for the Y flip |
| Mechanical layer | Courtyard, assembly (`*Fab`) or outline by its name, else `MechanicalN`. A board lists each `MechanicalN` in its layer table (signex #3133), after the copper rows, which keep their ids and order: every one an item is on (a board drawing, text, arc or dimension, or a footprint's drawing), and every one the source names in words of its own (not its default `Mechanical N`) though nothing is on it. The source's own name is the row's display name; the row has no layer type, as a native board's non-copper rows. So Signex counts the layer as the board's and names none as missing when a footprint is placed. The technical layers (silkscreen, mask, paste, courtyard, fab, outline) need no row: every board has them. Mechanical 17 to 32 (#80) are read from the side id or property token the format gives them (`docs/FORMAT_NOTES.md`, "Mechanical layers past 16") and named and typed from their header rows and the layer-kind table, as 1 to 16 are; the table's kind wins over a header kind text that differs (`layer.kind_conflict`). Items on a layer past 16 that the header does not define or enable keep their layer and are reported (`layer.mechanical_undefined`); a side id outside the format's families is reported and the layer byte used (`layer.id_unknown`). |
| Mechanical layer pairs (`MECHPAIR<k>L1` / `L2`, #84) | Read from the board or library header for any mechanical number. A board's pairs become its Signex mechanical layer pairs (signex #4331, `[[extras.board.mechanical_pairs]]`, no new format token), in source order: a footprint changed to the other side in Signex then swaps its drawings on them. No drawing is moved on import, since the source has a bottom part's drawings on the right layer already. A pair whose two layers are the top and bottom of one sided layer by their role (assembly or courtyard, #80) needs no pair, since Signex swaps those by itself. A pair Signex cannot hold is reported with why and left out (`layer.mechanical_pair_not_held`): a layer past Mechanical 32, a role layer paired with a plain mechanical layer or with a role layer that is not its other side, or a pair Signex refuses. A footprint library holds no pairs in Signex, so a library's are reported once (`layer.mechanical_pairs_not_carried`). Each pair that could not be read is reported (`layer.mechanical_pair_unread`). |
| Mechanical 33 and up | Role first: one the layer-kind table or its name makes a courtyard, assembly or outline layer is that technical layer, as Mechanical 1 to 32 are. Otherwise, Signex holds Mechanical 1 to 32 only: a board item keeps a layer of its own, `UnmappedMechanical<n>`, never another mechanical layer (`layer.mechanical_beyond`); a footprint graphic there is dropped ("Signex holds mechanical layers 1 to 32 only", `footprint.mechanical_beyond`). Each such layer is reported once. A side id decides the layer only on its placeholder byte (72 here; 31 and 54 for copper, row "Mid 31 and up, Plane 17 and up"); one that names another layer than an item's byte is reported and the byte kept (`layer.id_disagrees`). |
| Drill drawing, drill guide | `DrillDrawing`, `Notes` |
| Mid 31 and up, Plane 17 and up (#82) | Read from the side id on their placeholder byte (31, 54). When the board's V9/V8 stack rows list them, they are stack layers (row "Copper layers", #86). When the stack is the legacy chain, which is read by byte, or does not list them, a board item is on `UnmappedMid<m>` / `UnmappedPlane<m>`, never on another copper layer, each layer reported (`pcb.copper_layer_unheld`). Signex reads no such layer name, so that copper is in no fabrication output, DRC or connectivity until the layer is assigned in Signex. Plane 17 and up keep the plane rules of a plane outside the stack: a line or arc is a split line, dropped (`pcb.plane_split_line_dropped`); a fill or solid region is a void, a keepout on its `UnmappedPlane<m>` (`pcb.plane_void_keepout`), never positive copper. In a library such copper is refused as other inner copper is. |
| Any other layer | `Unmapped<n>`, reported |
| Board shape | board outline (arc edges flattened) |

**Approximations:**

- An octagonal pad is a custom outline cut as a library pad is (row "Pad
  octagon" above), with what the board cannot hold reported.
- Hatched pours become solid.

**Matched-length rules** (#107). Each `MatchedLengths` rule becomes a
skew-only length-matching group of the board
(`BoardOptions::length_groups`, signex #4365), named after the rule (a
name an earlier group has takes a number, `pcb.length_rule_renamed`,
info). Its first scope must be `InDifferentialPairClass('<class>')` (the
function name in any case, the class name in any ASCII case) and its
second `All`: the members are the positive then negative net of each
differential pair the class lists (`DifferentialPairs6/Data`, every pair
for the built-in all-pairs class), in the class's order. A first scope
`InNetClass('<class>')` (#163, same case rules) gives one group of the
net class's member nets in the class's order (every board net for the
built-in all-nets class); a member the board does not have is left out
(`pcb.length_rule_class_net_missing`), and the pair flags do not split
it, as a net class has no pairs. Its `TOLERANCE`
becomes the group's skew: the longest and shortest routed member may be
that far apart. A rule checks no target length, so the group has none
(target and tolerance 0): only the skew is checked. A rule with
`CHECKNETSINDIFFPAIR` `TRUE` and `CHECKDIFFPAIRVSDIFFPAIR` not `TRUE`
matches the two nets of each pair against each other only, so it becomes
one group per pair instead, named `<rule> <pair>`, each with the rule's
skew. A net is in one group only: a later rule's net that an earlier
group holds is left out (`pcb.length_rule_net_shared`). What the other
flags ask for (`CHECKOTHERS`, `CHECKXSIGNALS`, and the two pair flags of a
rule that gives one group) is not modelled: the groups check the skew
over their nets, and each such flag that is `TRUE` is reported once per
rule (`pcb.length_rule_flags`). A rule, or for groups per pair a pair, is not
imported, with why (`pcb.length_rule_not_carried`), when it is not
enabled or its `ENABLED` does not read; when its scopes are another form;
when the board's classes or its differential pairs do not read (the
pairs' fault named); when its class is not a pair class the board has,
names a pair the board lacks, or has no net; when its net class is not
one the board has, or has no net the board has; when its tolerance does not
read or is negative; or when fewer than two distinct nets are left (a
skew needs two): because earlier groups hold the rest, or because its
class (or, per pair, its pair) has fewer than two distinct nets (a pair
whose two names are one net, or a blank net name). A pair whose positive or negative net name is
blank, or names a net the board does not have, gives that side to no group and is said per pair
(`pcb.length_rule_pair_net_missing`). Members are named as the board
writes its nets, overlines in Signex's form (`RST\` as the board's net
for it), so the skew check finds them. Pair names, like class names,
compare in any ASCII case. A rule
with no `NAME` is named `MatchedLengths<k>`, `k` its place among the
matched-length rules; a group is named only once it is built. Rule kinds
are counted in any case, as they are matched; a rule with no kind counts
as `(none)`.

**Not imported:** 3D bodies, dimensions of the kinds Signex does not hold (row "Dimension" above), board cutouts outside a footprint,
design rules other than the solder mask, paste and matched-length ones
and the pour rules below (each kind reported once with its count,
`pcb.rule_kind_not_imported`; a clearance rule is still reported, as only
pours keep it), and classes. Recheck clearances in Signex before you
send a board out.

### Removed pad and via rings

The source can take the ring off a via or a through-hole pad on copper layers where nothing connects to it (#125). Signex holds these as the item's `removed_rings` copper tokens (signex #3499; the board is then written as `snxpcb/1.21` or later).

- **Where it is read.** A via's map is 32 bytes at 209..240 of its record. A pad's map is 32 bytes at 596..627 of its per-layer block. Each has one byte per legacy copper index (top, Mid 1..30, bottom), and any byte but 0 is removed. A record or block that ends before a byte keeps that ring. Layout: `docs/FORMAT_NOTES.md`.
- **Vias.** Each removed ring on a layer of the board's copper stack, inside the via's layers, becomes a token, in stack order. Anything else is not carried and is counted (`pcb.removed_ring_off_stack`).
- **Pads.** A plated through-hole pad carries its removed inner rings. A surface or unplated pad has no ring to remove: a byte set on one is counted with `pcb.removed_ring_off_stack`. A Signex pad keeps its outer rings, so a removed top or bottom ring stays (`pcb.removed_ring_outer_pad`). The pad of a bottom-side part carries its inner rings the same way (#176): an inner byte names an absolute board layer on either side (Mid 1 is Inner1 on a bottom-side part too), and only the top and bottom bytes swap with the side flip. **Open:** which outer byte a bottom-side pad sets is not confirmed on a sample; both are kept in any case.
- **Planes (#181).** The map has no bytes for plane layers, and the source never lands a via or pad on an internal plane: another net's hole (or one of no net) shows only an antipad grown from the hole. So every internal plane of another net than the item's (or any plane, for an item of no net) inside a via's layers, or passed by a plated through-hole pad (on either side of the board: a plane token is an absolute stack place), is added to the item's tokens, after the map's own, in stack order. Signex then draws no land there and clears the plane pour from the barrel, which is the antipad. Once per board, how many vias and pads lost a plane land (`pcb.plane_lands_removed`, info, detail `vias`, `pads`); these are not counted in `pcb.removed_rings`.
  - **Own net keeps its ring.** A via or pad of the plane's net keeps its ring there. Signex restores a removed ring live, after an edit that changes that net's copper (or the stack), where copper of the item's net meets it, and a plane pour of the item's net over the ring counts, so a removed own-net ring would come back silently. On a relief plane a pad with no ring would also take its relief gap from the hole wall, losing the copper ring the source keeps. With the ring kept, a Direct plane is still full copper (the land lies inside the pour) and a relief plane is as before.
  - **Left:** an unplated pad with a copper land still clears the plane from the land's edge, not the hole (signex #4425). A plane rule for some holes only, and the source's antipad for a connected hole reaching another net's area, are as under "Plane rules".
- **Not read:** the stack-table rows written after a via with removed rings, and the pad/via templates' `REMOVEUNUSED` key. Neither is needed for the map, and neither is confirmed.
- Once per board, how many rings were carried (`pcb.removed_rings`, info).

### Pad per-layer table

A full-stack drilled pad (stack mode 2) stores its copper size and shape by layer twice: in the main block and the per-layer slots (Pad copper sizes by layer, above), and in a table of per-layer rows after the removed-ring map (#162). The slots stay the source of the pad's copper; the table is only checked against them.

- **Where it is read.** The row count at 628 of the per-layer block, the row stride at 632, the rows from 636; each row's first 15 bytes give its layer id, shape, size and corner. Layout: `docs/FORMAT_NOTES.md`, "Full stack per-layer table".
- **Which rows.** Each layer of the board's copper stack that is Top, Mid 1 to Mid 30 or Bottom is looked up by its layer id, never by the row's place: the rows are not stored in layer order. Rows for mid layers the board does not have may hold leftovers and are not compared. A plane or a mid layer past Mid 30 has no slot to compare with. The solder mask and paste rows and the row of unknown meaning (id 0x01800004) are not compared.
- **What is compared.** The row's size (x and y) and shape against the main block's top, mid (Mid 1) or bottom value, or slot n − 2 for Mid n (a zero slot gives that layer the mid size, #161, and the row is compared with that). Shapes compare by the face rule ("Pad shapes and corners"): the pad's code 4 with no corner is round. A row is a rounded rectangle only by its code (9), and its corner is compared only where the pad's face is a rounded rectangle too: on round pads the rows hold a corner the per-layer corners do not. A pad whose per-layer block does not read whole is not compared. A layer whose row differs is reported once per pad and layer, naming the pad, the layer and both values (`pcb.pad_layer_table_unmatched`, why `row_differs`, detail `differs`: `size`, `shape` or `corner`); the pad keeps its slot's size.
- **A table that does not read** (the block ends inside the row count or stride, a stride shorter than 15 bytes, or rows running past the block's end) is reported once per pad and not compared (`pcb.pad_layer_table_unmatched`, why `table_short`, `stride_short` or `rows_past_end`). A pad with no table, a table with no rows, or no row for a layer says nothing; a pad whose slots do not read is reported by the per-layer block reports, not here.
- Only full-stack pads are checked: simple and top-middle-bottom pads do not use the slots. **Open:** which store the source draws when the two disagree; no sample pad has a differing row.

### Pads on a solder mask or paste layer

A pad of a placed footprint with no hole whose layer is a solder mask or paste layer opens that layer only: it has no copper, and no opening on any other layer. A Signex pad always has copper, so such a pad is carried as a filled drawing of its footprint on its layer, with the pad's outline at its own size (a rectangle or an octagon exactly; a round or rounded shape as the polygon that holds its curve, the one pad contacts are judged on). The footprint keeps no pad for it. A paste or solder mask region linked to the pad on its layer draws the opening instead, so the pad's own outline is not drawn too. A custom mask shape of the pad on its layer is not carried: its own outline is drawn, reported (`pcb.pad_opening_shape_unheld`, approximated). A pad whose outline has no area (a zero size) draws nothing, reported (`pcb.pad_opening_no_area`, dropped). Its per-layer block is checked as any board pad's (`pcb.pad_shape_arc` and the unread-block report). Once per board a line names these pads (`pcb.pad_opening_drawn`, info). A free pad of this kind is converted as before, as a pad.

### Board text fonts

A free board text (one that belongs to no footprint) the source draws in a TrueType font keeps its face on the Signex board string (#145, `BoardText::face`; bytes: `docs/FORMAT_NOTES.md`, "Board text fonts"):
- **Family, bold, italic:** the TrueType font name, bold and italic as stored. A bold string whose family has no bold face among the project's fonts is drawn from its regular face, not emboldened, and counted once per board (`pcb.text_bold_drawn_regular`). A text of a font kind the format does not define is read as TrueType, as the reader names its font.
- **Inverted:** an inverted TrueType string is knocked out of a solid box, with the source's margin (internal units to mm). A margin over 100 mm, the most Signex draws, or one the record ends before, is left unset, so Signex uses its own share of the text height. Where the source's box is its saved text box (the "use inverted rectangle" byte, set on every inverted sample) and the text is framed, the frame (width at 124 along the line, height at 128 across it, internal units to mm) is carried as the string's saved box (`inverted_box`, signex #4585), which Signex draws centred on the ink. It is carried only for the justifications whose knockout is measured centred on the ink: centre-middle (5) and centre-bottom (6), within 10 µm on every string checked. A board with one is written as `snxpcb/1.35`, which a Signex build before saved boxes opens read-only. A string of another justification, an unframed string, or a frame with a side of 0 or over 1000 mm (which Signex does not draw), carries no box and is drawn as the glyphs plus the margin. The knockout line (`pcb.text_knockout_box`) counts each.
  - Follow-up: an unframed inverted string with the saved-box byte gets no box, although the source stores a box at 124 and 128 for unframed text too.
  - Follow-up: measure where the source puts the knockout for the other justifications, and carry their box where it is centred on the ink.
- **Inverted stroke text:** stays plain, as the source draws it; Signex would knock out a stroke string with the flag set, so the flag is not carried.
- **Font files:** a project import copies the font files the board embeds into the project's fonts (#168, "Embedded fonts" below). Signex reads a board string's font only from the project's own fonts folder, and draws it in the stroke font with a Messages line while the family is not there. A board imported alone has no project, so nothing is copied, and one line says so (`pcb.embedded_fonts_no_project`).
- **Format:** a board with such a string is written as `snxpcb/1.27`, which a Signex build before board string faces opens read-only. A board with none keeps its token and bytes.
- **Size and anchor (#180):** the source's height is the face's cell height and its position the left end of the baseline (framed: the frame's lower-left corner); Signex's size is the cap height and its position the centre of the line's box, the advance width by the cap height. So each string is converted with the metrics of the face Signex draws it in, found by Signex's own lookup over the project's font files: a file listed under the family whose face registers the family itself, chosen by slant and weight, between equals the first by file and face index (so of two versions of one family, the one Signex draws is measured):
  - **Scale:** font units per text height are the cell height: the `OS/2` table's Windows ascent plus descent, else (no `OS/2` table, or one too short for them) the `hhea` ascent plus descent, which every face has; a negative descent is taken as 0.
  - **Size:** the cap height at that scale: the one the face states (`OS/2` version 2 and up), else the top of its "H" as the glyph states it, when Signex may walk the glyph (an "H" past its bounds on parts or points is not), else 0.7 of its em, the order Signex reads it in.
  - **Glyphs:** each character's glyph is found as Signex finds it (Signex #4535): through the face's Unicode character map, or, in a symbol font, which has none, at U+F000 plus the character's code in its Windows symbol map, for a code below U+0100. A character the face maps to no glyph is measured as its glyph 0.
  - **CFF faces (#206):** a face with CFF outlines and no TrueType ones (an `.otf` file) is measured by the same rules. Its glyphs state no box, so each character's box is the ink Signex draws it with, walked by Signex's own CFF reader and within its bounds. Its cap height is the one Signex draws the face at (the stated one, else its "H", else 0.7 of its em), read as a character's advance over its drawn width. Each character is drawn at a cap height of 1 mm, or at the text's height when that is smaller (Signex walks a curve to 0.001 mm at the size it draws, so a smaller size walks fewer points). A character the face lacks is not measured (`outlines_refused`), and the whole line must also draw at the size it is given, else it is not measured either. Each character is drawn once per face and size, and drawn again for a larger text, whose curves are walked finer; the drawing is bounded per board as Signex bounds a board's glyphs: 400 000 outline points for the board strings, designators and comments together, each draw charged what Signex's own board bound charges it (#212): the outline points it walked (not the fewer its filled glyphs keep), nothing for a character the face lacks or a face whose outlines do not read, and the most one string may walk (50 000) for any other refusal; and at most 4096 draws, each of which reads the face again. Past either bound, the board's remaining CFF texts are not measured (`outlines_refused`). A face with both kinds of outlines is measured by its TrueType ones, as Signex draws it. The source lays a CFF line out as a TrueType one (its anchor, frame and snap point below, all by its ink), then draws its ink further along its line by the line's drift (#208): the line's lead less the left edge of the face's box (the `head` table's x minimum), as if the pen stood at that edge. So the first ink is that edge's distance plus the first glyph's left side bearing past where the TrueType rule puts it, in every column, snapped or not, mirrored with the text. A line with no ink has no drift (`docs/FORMAT_NOTES.md`, "Unframed text").
  - **Anchor:** the centre of the line's box in the text's own frame, moved from the position by half the line's advance width (the advances of its characters, no kerning) and half the cap height. Unframed, inverted or not (#192), it is moved back by the line's lead: the advances of the glyphs with no box before the first glyph that states one (leading spaces), plus that glyph's left side bearing (the left edge of the box it states; the outline is not walked for it), or 0 when no glyph states a box; so the first ink, not the pen, starts at the position, as the source draws a single-line TrueType string, inverted or not. The source's knockout is the line's ink box (widened over spaces) grown by the margin; Signex's follows the ink too (signex #4541). Framed, the line sits in the frame by the justification, inverted or not (#189), by its ink across, from the left edge of the first glyph that states a box to the right edge of the last one (glyphs with no box, such as leading or trailing spaces, carry no ink; with none stating a box, the line sits by its advance width with no margin; a negative margin, or one over the knockout's cap of 100 mm, is taken as 0), and its cap height up from the baseline, inset by the text's margin (the inverted margin field, mils) on the justified sides: left-bottom, the ink starts the margin in from the frame's left edge and the baseline sits the margin up from its bottom; a centred column or row is not inset. Only the left column and the bottom and middle rows are measured on the samples; the right column, the top row and the centred column's ink centring are inferred from them (`docs/FORMAT_NOTES.md`, "Framed text"). A line whose ink drops below the baseline still sits on it. A justification the format does not define is taken as left-bottom and counted (`unknown_justification`). The text's own x is then mirrored for a mirrored text and turned by the rotation, about the position (`docs/FORMAT_NOTES.md`, "Board text anchor"). A text with a snap point is placed from it instead (below).
  - **Snap point (#190):** with its justification marked valid and its snap point set, the source draws the text from the snap point, not its stored position, which can be many mm away (about 20 mm on one sample). The origin is then the snap point less the offset to the point the justification names on the text's box, mirrored and turned with the text: half the box's width and height in the justification's column and row, floored in the source's internal units (10 000 a mil), and the turned offset rounded in them. The box is a frame's rectangle from its corner; unframed, the line from its first ink and baseline, across the glyphs' boxes and over every glyph with no box (a space) from its pen to its advance, and up the glyphs' boxes, grown by the margin on every side, inverted or not (whether the source grows the box of a text that is not inverted by the margin is not established; it is grown here). From that origin, the string is placed as above: unframed by its first ink, framed in its frame, and a CFF line then moved by its drift (above; seen framed, inferred unframed). A centred string's box centre is the snap point. These keep their stored position: texts without a snap point; a text whose justification the format does not define (past 9), snap point or not; stroke board strings; and TrueType strings that are not measured (no face at hand, several lines, or the other cases under "Not measured" below), which keep their saved height and position whether or not they have a snap point.
  - **Not measured:** the string keeps the source's height and position, and one line per board counts such strings by why (`pcb.text_truetype_unmeasured`, detail `why`) and names the families of those with no face at hand (detail `families`): no face of its family among the font files (`no_face`; a board imported alone has none), a face with neither TrueType nor CFF outlines (`no_outlines`), a CFF face Signex draws the string in the stroke font from (`outlines_refused`: a character the face lacks, or a glyph past Signex's bounds; also a CFF text past the board's CFF bounds, above), a cell height not above 0 (`zero_cell`), a height not above 0 or a height or rotation that is not a finite number (`unusable_values`), or several lines (`multi_line`: Signex draws one line, and the source's line spacing is not read).

Once per board with such strings a line names the families to add to the project's fonts (`pcb.text_font_families`): in a project import, only those not copied from the board's embedded fonts, compared without case, and no line when every family was copied. One counts the knockouts drawn differently (`pcb.text_knockout_box`).

**Mirror (#187, #209).** The source keeps a mirror flag per string, stroke or TrueType. Signex draws a board string mirrored on a bottom-side layer and unmirrored on any other, unless the string sets its own mirror (`mirrored`, signex #4503). A free board string whose flag differs from its layer's side, such as an unmirrored string on a bottom layer or a mirrored one on a top or mechanical layer, is written with its flag as its own mirror, and the board is written as `snxpcb/1.33`. A string whose flag matches its side sets no mirror, so a board whose strings all follow their side keeps its bytes and its older token. Nothing is reported. A footprint's designator and comment cannot set a mirror of their own: Signex mirrors them by their footprint's side, and one mirrored otherwise is still counted (`pcb.footprint_text_approximated`, `mirror_differs`, #160). A footprint's free text, one of its own texts that is not its designator or comment, can (signex #4582): Signex mirrors it by its footprint's side, whatever the text's own layer, unless it sets its own mirror. One whose flag differs from its footprint's side is written with its flag as its own mirror (#214), and one that follows the side sets none. Nothing is reported.

A footprint's designator and comment keep their face as a board string does (#203, "Designator and comment texts" below).

**Footprint free text (#214).** A footprint's free text is drawn by Signex as the board string it would be (signex #4582, pcb-geom `footprint_free_text`), so it is converted by the board string rules above:
- **Face:** a TrueType text, or one of a font kind the format does not define, keeps its family, bold, italic, knockout and margin, by the same rules and caps; an inverted stroke text stays plain; a stroke text and a barcode set no face. The faces are counted apart from the board strings' in the families line (`pcb.text_font_families`, detail `free_texts`) and the knockout line (`pcb.text_knockout_box`), whose messages name them footprint free texts.
- **Mirror:** its own mirror only when its flag differs from its footprint's side (above).
- **Size and place:** a TrueType text measured in a face at hand is sized by its cap height and its anchor is the one the same string would take on the board ("Size and anchor"), made footprint-local; Signex centres the text on it, as it centres a board string. One that is not measured keeps its saved height and position and is counted in a line of its own, worded for footprint free texts (`pcb.text_truetype_unmeasured`), as are a bold text drawn from a regular face (`pcb.text_bold_drawn_regular`) and a justification the format does not define (in the unmeasured line, `unknown_justification`). A stroke text keeps its saved height and position.
- **Turn:** its own turn relative to its footprint, as before ("Turns" above).
- **Format:** a board with a free text that sets a face or a mirror is written as `snxpcb/1.34`, which a Signex build before footprint free text styles opens read-only. A board whose free texts set none keeps its token and bytes.
- An empty free text sets nothing and is placed as saved.

No text has a barcode in Signex, so a barcode is drawn with Signex's stroke font (#126), and once per board a line counts them (`pcb.text_font_stroke`, detail `barcodes`). Only imported barcodes with something to draw are counted. One dropped from the multi-layer, or an empty one, is left out, and so is a hidden designator or comment (#160): neither tool draws it. A barcode counts whether or not it belongs to a footprint. A board with no barcode gets no line.

### Embedded fonts

A board can carry its own copies of the TrueType and OpenType fonts its strings use (`EmbeddedFonts6`; bytes: `docs/FORMAT_NOTES.md`, "Embedded fonts"). A project import copies every one of them into the project's fonts folder and lists it in the `.snxprj` font list, so board strings find their face there (#168). Commercial faces are copied too (maintainer decision of 2026-12-31); the person decides what to keep.
- **File:** `assets/fonts/<sha256>.ttf` (`.otf` for CFF outlines), the name the project font list requires: Signex draws a board string only from a file named by the hash of its bytes. Two records with the same family and style but other bytes get two files; the same bytes, from one board or several, are written once and listed under each family and style that named them.
- **Listed:** under the record's family name (its full name when the family is empty), with the record's style and the font's own embedding permission (`OS/2` `fsType`; none without the table).
- **One line** names every font copied, with family, style and file (`pcb.embedded_fonts`).
- **Skipped and reported** (`pcb.embedded_font_skipped`, detail `why`), the import goes on: a record with no name (`no_family`); a payload over 64 MiB (`payload_over_cap`, not read); a payload that is not a whole zlib stream (`not_zlib`) or ends before its end (`payload_cut_short`); a file over the 32 MiB a project font may be (`file_over_cap`); one that is not a single TrueType or OpenType file: no sfnt magic, a collection, a table directory past the file's end or no `head` table (`not_a_font`); a font that forbids embedding, which the project font list refuses (`restricted`, maintainer decision of 2026-12-31: skipped, and its line names the family and says the font forbids embedding, so the user can install it themselves); a font whose embedding permission does not read (an `OS/2` table too short for its version, or `fsType` flags no version defines), taken as forbidding embedding and worded so (`permission_unread`); a record that would take the project past the 64 files or 64 MiB it loads (`project_limit`); a file the project's font list refuses, which is then neither written nor carried (`not_listed`).
- **Cheap refusals first:** once the project's 64 files or 64 MiB are used, later records are refused (`project_limit`) without being inflated, even one whose bytes an earlier record already copied; every other record first inflates only its first four bytes, and one with no sfnt magic is refused there (`not_a_font`), so a crafted board cannot make the import inflate 256 large files of zeros. The whole file is then inflated under the smaller of 32 MiB and the larger of what the project has left and its largest file copied: a record whose bytes an earlier record copied costs nothing, so with fewer bytes left than that file it is still listed under it (#173); a new file the bytes left cannot hold is refused (`project_limit`).
- **Carried families:** a family counts as carried for the board's families line (`pcb.text_font_families`) when any one of its styles is copied. A string in a style that was not copied, such as Arial Bold when only Arial Regular is allowed, is drawn in the nearest copied style of the family, and the skipped style has its own line.
- **Storage not read whole** (`pcb.embedded_fonts_unread`, once per board): a record cut short, with a name over 1024 bytes, or past the 256 records read from one board stops the read there, and the records before it are copied; bytes after the header's count of records, and a header that counts more records than the data holds, are named too. Without a header every record the data holds is read.

### Designator and comment texts

Each component's designator and comment text record becomes its footprint's `Reference` or `Value` property (#160; fields: `docs/FORMAT_NOTES.md`, "Board text anchor"). The text is the footprint's designator or comment, as before.
- **Shown:** the component's `NAMEON` (designator) or `COMMENTON` (comment) switch, read case-insensitively; `FALSE`, `0`, `NO` and `OFF` hide it. A component with no switch shows its designator and hides its comment, as the reference material says; no sample omits the switch, so each such text is counted in the board's line (`switch_absent`). A hidden text is carried hidden, so turning it on shows the saved text.
- **Layer, height, turn:** the record's layer; its height as the property's height (Signex's cap height); its turn made relative to the footprint, as for a footprint's other texts.
- **Face (#203):** a TrueType text, or one of a font kind the format does not define, keeps its family, bold, italic and knockout on the property's face by the board string rules ("Board text fonts" above): the same inverted margin and its cap, an inverted stroke text kept plain, and the families counted in the board's one families line (`pcb.text_font_families`, detail `footprint_texts`) and knockout line (`pcb.text_knockout_box`), whose message names the kinds of text whose knockout differs. Hidden designators and comments are counted in those two lines too, as turning one on draws it in its face. A stroke text and a barcode keep the default face. A board with such a text is written as `snxpcb/1.32`, which a Signex build before footprint text faces opens read-only.
- **TrueType size and place (#203):** a TrueType text measured in a face at hand is sized by its cap height and centred on its anchor, with the same metrics, snap point and frame rules as a board string ("Size and anchor"), so the property is centre-justified at the point the board string would take. What is measured is the property's value, the text Signex draws: the source designator or the comment's parameter where those differ from the record's text, so the line keeps its start (or, snapped, its justified point) where the source has it. A TrueType text that is not measured keeps its saved height and the stroke place below, and one line per board counts such texts by why (`pcb.text_truetype_unmeasured`, worded for designator or comment texts, apart from the board strings' line); bold texts drawn from a regular face have their own line too (`pcb.text_bold_drawn_regular`). Only shown texts are counted in these two lines, and only texts that are placed: a hidden one is not drawn (#160), and a dropped one (`unplaced`) is not carried.
- **Place:** Signex centres the text's cap height on the property's position. With no snap point the source's position is the start of the baseline, so the position is moved up by half the height and the line starts there (left). With the justification marked valid and a snap point set, the snap point is the point the justification names on the text's box: the line is justified by its column (left, centre, right). The box is the stroke box: the height, reaching past the ink by half the stroke width and by a margin. A TrueType text takes the inverted margin, inverted or not, by the one margin rule a board string's box takes ("Size and anchor"; a negative margin, or one over the knockout's cap, is none) (#191); a stroke text takes it only when it is not inverted, as no margin is known for a stroke box. So for the top or bottom row the position is moved across the line by half the height plus that, and for the left or right column along the line by that, to the start or end of the line. A framed text with no snap point is placed by the point its justification names on the frame.
- **Approximated** (`pcb.footprint_text_approximated`, detail counts): a shown text mirrored other than its footprint's side, drawn mirrored by the side as Signex does (`mirror_differs`); a shown stroke text whose stroke width is not Signex's 0.15 of the height (`stroke_differs`); a framed text, drawn as one line (`framed`); a text of several lines, drawn as one line (`multi_line`); a justification byte past 9, placed by the baseline start (`unknown_justification`). `framed` and `multi_line` come from the stroke place; a measured TrueType text is placed by its face and not counted in them. A TrueType text of several lines is not measured, so it is counted twice: here (`multi_line`) and in `pcb.text_truetype_unmeasured` (`multi_line`). `unknown_justification` also counts a measured TrueType text that a frame or snap point places by the undefined byte (taken as left-bottom). A barcode designator is drawn with Signex's stroke font and counted in `pcb.text_font_stroke`.
- **Copper:** Signex counts a designator or comment on a copper layer as copper of no net (signex #4383): its design rule check measures it, and the pour fill and the router keep clear of it. The importer carries the text on its layer as the source has it and reports nothing of its own for it.
- **Not carried** (`pcb.footprint_text_dropped`): a second designator or comment text of one component (`extra`); a text at a place or turn the footprint cannot hold (`unplaced`).
- **Not done:** an inverted TrueType text that is not measured has its box from the stroke rule above, grown by the margin (#191), not from its glyphs. The auto-position keys (`NAMEAUTOPOSITION`, `COMMENTAUTOPOSITION`) are not read: they do not move the saved text. Designator and comment texts in a footprint library are not read (not described for libraries). Where the snap point is set, the text's box is not measured: the named point is taken as the box's, so a descender or a TrueType glyph's offset is not followed.

Once per board with such texts a line counts the designators and comments carried and how many are hidden (`pcb.footprint_text`, info).

### Openings over copper regions and fills

A copper region, fill (#132), track or arc (#34) opens the solder mask or paste over itself only where the board's mask record for it says so (`ExtendedPrimitiveInformation`; `docs/FORMAT_NOTES.md`, "Primitive mask and paste openings"). With no record it opens nothing. A region's or fill's opening is a filled drawing on the mask or paste layer of its side, a track's or arc's a line or arc drawing there: a drawing of its footprint when it has one, so it moves with the part, else a board drawing. Once per board a line counts them (`pcb.copper_openings`, info).

- **Side:** only copper on the top and bottom copper layers opens, the top films from the top, the bottom films from the bottom; inner layers never.
- **Expansion:** `Manual` takes the record's own length. `Rule` takes the board-wide rule's value: the solder mask rule (4 mil when the board has none), on the bottom its separate bottom value when it keeps one (`USESEPARATEEXPANSIONS`, `EXPANSIONBOTTOM`); the paste rule (0 when it has none; no paste when it uses no paste).
- **Shape:** the opening is drawn from the region's vertex list in `Regions6`, not the arc outline of `ShapeBasedRegions6`, so a region whose record holds arcs that list does not is not opened (below). A free region's holes (#34) are part of its shape: grown, every hole narrows by the expansion and one narrower than twice it closes; shrunk, the holes widen. A drawing holds no holes, so an opening left with holes is cut, by straight lines through its holes, into pieces without holes that meet along the cuts and cover it exactly; only where that cannot be done, or the cut would work over more than 2^22 holes times corners for one opening (2^26 for all of a board's), does it open solid over them, counted (`holes_filled`, below). A free region whose holes did not read opens over its outline alone, as its copper is (`holes_unread`, below). A footprint's region with holes is not opened, as its copper is not carried. Expansion 0 opens the exact outline. A region grows (or shrinks) with round corners, chorded by the board geometry's own resolution rather than the source's, a difference within a chord's sag; a shrink can leave several pieces, all opened, or none. A fill's rectangle grows with sharp corners, turned as the fill; a fill with no area, or one shrunk to nothing, opens nothing and is not counted. A track or arc opens along its own line or curve at its width plus twice the expansion, with the same round ends; a full-circle arc grows on both edges. One shrunk to no width opens nothing and is not counted. Only Rule arcs (and fills) are confirmed against the source's output; Rule tracks and Manual tracks and arcs follow the same model but are not, and the Manual ones are counted (below).
- **Not opened:** a region that is a pad's custom shape (its pad opens it); paste over a polygon or board cutout (the solder side follows the record). Keepouts and pour pieces are not opened and are counted as not carried: the source format says nothing of keepouts opening, and Signex fills pours again, so a piece's outline is not the copper the board will hold. This is the conversion's choice.
- **Approximated** (`pcb.copper_opening_approximated`, detail counts): the board-wide rule's value used where narrower rules may cover the copper (`scoped_rule`) or the rules do not read (`unread_rule`); a percent paste rule, opened with no expansion (`paste_percent`); a manual length that does not read, opened with no expansion (`manual_unread`); an opening left with holes (a free region's own, #34, or a grown outline's) that could not be cut into pieces, opened solid over them (`holes_filled`); a free region whose holes did not read, opened over its outline alone (`holes_unread`, #34); a track or arc side opened in Manual mode, its model not confirmed against the source (`manual_unconfirmed`, #34; one that shrinks to nothing is not counted).
- **Not carried** (`pcb.copper_opening_not_carried`, detail counts): records naming no region, fill, track or arc of the board, or another kind; regions whose pad link does not read (`pad_link_unread`), whose record is not read whole or that are a footprint's with holes (`outline_not_whole`), whose copper is not carried either; keepouts and pour pieces (a pour's regions, tracks and arcs); outlines the geometry cannot grow; records repeating a primitive already opened, which opens once (`repeated`); a record stream that does not read to its end, or holds more than 100 000 records, which are not read (`cut_short`).
- A fill whose bytes 37..42 are not zero is counted once per board (`pcb.fill_expansion_bytes_unused`): they look like expansions, their meaning is not settled, and they are not used.

### Pour rules

Read for each polygon pour from the board's enabled rules, highest priority (1) first (#123). A rule's scope is read for a pour as `All`, `InPolygon` or `InNet('<name>')`; any other form is not evaluated.

- **Clearance** (`Clearance`, not `NETSCOPE=SameNet`): the first rule with the pour on one side and `All` on the other sets `Zone.clearance`. Its value against a pour is the `OBJECTCLEARANCES` entry for each copper kind paired with `ClearanceObj_Poly` (Arc, Track, SMDPad, THPad, Via, Fill, Region, Poly; 1/10000 mil), else its `GAP`. Where these differ the pour keeps the widest, reported (`pcb.pour_clearance_by_object`). A rule above it that covers the pour against some objects only (another net, a class, a layer) is not carried, reported (`pcb.pour_clearance_scoped`). With no deciding rule, or a value that does not read or is 0, the pour defers to the board's clearance (`pcb.pour_rule_unread` for the value).
- **Connect** (`PolygonConnect`): the first rule with the pour on one side (`All`, `InPolygon`, or `InNet` of its net) and `All` on the other, or `InNet` of the pour's own net there too, as a pour joins only its own net's objects (#198); a rule for another net's pours does not cover it. A rule that sets its values per object kind (`THPAD.`, `SMDPAD.`, `VIA.` keys, #194) gives the pour the values of the pad kind of its net that it meets: pads whose centre is inside its outline and outside its holes, plated through-hole pads on every copper layer, surface pads on their own (unplated holes are never joined and count as neither). So an inner-layer pour takes the through-hole values. Signex holds one style per pour, so a pour that meets both kinds, which the rule joins differently, takes the kind with more of its net's pads (through-hole on a tie) and is reported (`pcb.pour_connect_by_kind`, detail `rule`, `layer`, `kept`, `through_hole_pads`, `surface_pads`). A pour that meets no pad of its net, or whose net the board does not list, takes the through-hole values. A via style that is set and is not `Direct` is reported as `pcb.pour_connect_scoped`, as Signex joins vias directly. `CONNECTSTYLE=Direct` turns thermal relief off; `Relief` turns it on with `AIRGAPWIDTH` as the air gap and `RELIEFCONDUCTORWIDTH` as the spoke width. Signex draws 4 spokes along the pad's axes: other `RELIEFENTRIES` or `POLYGONRELIEFANGLE` are reported (`pcb.pour_relief_spokes`). Another style, or a value that does not read, keeps Signex's relief for that field (`pcb.pour_rule_unread`). A rule above it for some objects only is not carried (`pcb.pour_connect_scoped`), except `IsVia` with `Direct`: Signex joins vias directly already. A rule above it with one `HasFootprint('<pattern>')` on the objects' side (scope 1) and the pour on the other (#200) goes to the pads: each pad the pour joins (as above) of a placed part whose footprint name the scope matches, as every scope is read (letter case folded, `*` and `?` as wildcards; "Scope expressions" in `docs/FORMAT_NOTES.md`), takes the style of the first such rule by priority, and its `AIRGAPWIDTH`, `RELIEFCONDUCTORWIDTH` and `RELIEFENTRIES` (1 to 4) for a relief, of the pad's kind where the rule sets its values per kind, as the pad's own connect style and values (signex #4559; a board with such a pad is written as `snxpcb/1.31`), where they join it otherwise than the pour. A pad's own connect style holds for every pour of its net in Signex, the plane pours too (Plane rules, below): a pad that meets a plane of its net (a plated through-hole pad with its centre on it) which would then join it otherwise than the plane's own rules say keeps following the pours, reported once per board (`pcb.pad_connect_plane`, detail `pads`: `component`, `pad`, `plane`). The rule is not reported; a pattern no part has changes no pad and is not reported either. A value that does not read follows the pour (`pcb.pour_rule_unread`); a `POLYGONRELIEFANGLE` other than 90, or spokes outside 1 to 4, are reported (`pcb.pour_relief_spokes`). `HasFootprint` on the pour's side is not read and is reported as before.
- **Board outline** (`BoardOutlineClearance`): the first rule with `All` on both sides becomes the project's DRC rule `rule board_outline_clearance on edge require clearance >= <GAP> then error` (`rules.drc.dsl`); a `GAP` of 0 writes no rule. Each pour takes its own edge clearance (`Zone.edge_clearance`, signex #4389; #128) from the first rule by priority with the pour on one side (`All`, `InPolygon`, or `InNet('<net>')` of its net) and `All` on the other: the rule's value for pours (`ClearanceObj_Poly-ClearanceObj_OutlineEdge`), else its `GAP`, above or below the value for all copper, so Signex's fill and board check use it for that pour. With both 0, or no such rule, the pour sets none and follows the board. In a project, a pour whose value equals the project's edge rule also sets none and follows the rule; a board imported alone has no rule to follow, so its pours keep their value. A value for pours that is present but not a length is reported (`pcb.pour_rule_unread`, field `ClearanceObj_Poly-ClearanceObj_OutlineEdge`) and the pour keeps the `GAP`; a readable value for pours is kept when the `GAP` does not read. A rule for some objects other than pours alone is reported (`pcb.edge_clearance_scoped`): its tracks, pads and other copper lose it; one for a net (`InNet`) is kept on that net's pours. A rule that may cover a pour in a scope not read for pours (`InNetClass`, or the pour paired with something other than `All`) is skipped for the pours, which take the next rule, and reported (`pcb.pour_edge_scoped`). A board imported alone has no project: the rule for tracks, pads and other copper is reported, not written (`pcb.edge_clearance_no_project`).
- **Plane rules:** `PlaneConnect` and `PlaneClearance` set the plane pours (Plane rules, below), not polygon pours. A pour's neck width is its own setting, not a rule (Island removal, above).

### Clearance rules

The board's enabled `Clearance` rules for its copper other than pours (#155), highest priority (1) first; the first rule that covers a pair of objects is the one the source applies, so each rule is read in that order. A rule whose `ENABLED` or `PRIORITY` does not read may rank anywhere and is not carried (`pcb.clearance_rule_uncertain`). A disabled rule for a net, a class or two classes is written as `disabled rule ...`, kept and not applied, as in the source; a disabled board-wide rule is said (`pcb.clearance_rule_disabled`), as the board setup has no place for it. Fields: `docs/FORMAT_NOTES.md`, "Design rules".

- **Board-wide:** the first rule with `All` on both sides sets the board's clearance (`PcbSetup.clearance`), for a board imported alone too. A value equal to Signex's default writes the same board and is said (`pcb.clearance_default`). Every rule below it never applies in the source, and is left out and said (`pcb.clearance_rule_shadowed`).
- **Scoped:** each rule above the board-wide one becomes a line of the project's DRC rule text (`rules.drc.dsl`): `InNet('<net>')` with `All` as `when net == "<net>"`, `InNetClass('<class>')` with `All` as `when class == "<class>"`, two classes as `when class == "<a>" and other_class == "<b>"`, each `require clearance >= <value> then error`. Net names are the board's (overlines as Signex writes them); a name or class the board does not have, a name pattern, a name holding a double quote, a net paired with a net or a class, and any other scope are not carried (`pcb.clearance_rule_scoped`). Two classes are read in one order, so a rule for A with B and one for B with A cover the same objects. A rule for the same objects as one above it never applies and is said as shadowed; a value equal to the board's writes no line (`pcb.clearance_rule_redundant`) unless another kept rule covers some of its copper, where Signex could apply that one instead. A value over 100 mm, more than the rule text holds, is not carried (`pcb.clearance_rule_too_large`).
- **Net classes:** the board's net classes (named, not the built-in ones) become the project's (`net_classes`), members by the board's net names, so `class ==` finds them. A class whose name repeats an earlier one, case aside, is left out (`pcb.net_class_repeated`).
- **Object pairs:** a rule's value for each pair of tracks (arcs with them), pads (both kinds) and vias, when it differs from the rule's own value, becomes a line `between <a> and <b>` with the rule's scope; where the kinds one rule-text object stands for differ, the widest is kept. Signex checks fills, regions and texts on copper with the rule's own value and holes not against copper, so a value for fills, regions, texts or holes that the rule's own value does not give is not carried, nor a value of texts or holes against pours; both are said (`pcb.clearance_by_object`). Pours keep their own clearance against the other kinds (Pour rules, above). The table's object kinds are read in their exact case: an unknown one makes the table unread. `IGNOREPADTOPADCLEARANCEINFOOTPRINT=TRUE` is said (`pcb.clearance_ignore_pad_to_pad`): what it changes is not settled.
- **Where Signex differs:** between two nets the source applies the first rule by priority that covers them. Signex takes, on each side, the most specific written rule for that side's net (its own net, then a pair of classes, which covers a net of either class facing the other, then a class), else the board's, and keeps the larger side; a net in more than one class has, in Signex, the class the project lists first. Every pair of the board's nets (and copper of no net) is read both ways. Where Signex asks more than the source applies it is said as stricter (`pcb.clearance_rule_stricter`), where less as looser (`pcb.clearance_rule_looser`), once for each pair of the rule the source applies and the rule Signex applies, with one pair of nets for an example. Examples: a net or class rule asking less than the board's keeps the board's against other copper; a net rule below a class rule holding the net takes the net's own; a pair of classes ranks above a rule for one of them. A rule's object-pair value asking less than the board's same pair is said as stricter too. The nets of a class rule that are also in a class listed before it are said by name (`pcb.clearance_class_overlap`). A rule for copper of one net only (`NETSCOPE=SameNet`, `SameNetOnly`) is not carried (`pcb.clearance_same_net`); `AnyNet` keeps the check between nets (`pcb.clearance_any_net`), and `LAYERKIND=AdjacentLayer` keeps the check on each layer (`pcb.clearance_adjacent_layer`). A rule whose value does not read is not carried (`pcb.clearance_rule_unread`); one whose pair values do not read keeps its own value for every pair (`pcb.clearance_pairs_unread`).
- **A board imported alone** has no project for the scoped lines and the net classes: once per board, their counts are said (`pcb.clearance_no_project`).
- **Known limits of that reading:** it compares each rule's own value only. An object-pair line of a net or class rule ranks, in Signex, with a class pair, and the strictest of equals wins, so it can only make Signex stricter than said. Past 512 ways of reading the nets the comparison is not run, and that is said (`pcb.clearance_reading_skipped`).
- **Known limit, several boards:** a project's rule text and net classes come from its first board, as its board outline rule does; each other board sets its own board-wide clearance only, and its scoped rules and classes are not carried, with no line for it yet.

### Width, via and hole rules

The board's enabled `Width`, `RoutingVias` and `HoleSize` rules (#155), each kind read by priority, the first rule that covers an object being the one the source applies. A rule's scope is its first: `All`, `InNet('<net>')` or `InNetClass('<class>')`, as for clearance rules; any other scope is not carried (`pcb.rule_scoped`). A rule whose `ENABLED` or `PRIORITY` does not read is not carried (`pcb.rule_uncertain`); a rule below a rule for the same objects, or below the board-wide one, never applies (`pcb.rule_shadowed`). Fields: `docs/FORMAT_NOTES.md`, "Design rules".

- **Board-wide:** the first rule with scope `All` sets the board setup: a width rule its smallest and preferred track width (`PcbSetup.track_min_width`, `trace_width`), a via rule its smallest and preferred via diameter and drill (`via_min_diameter`, `via_diameter`, `via_min_drill`, `via_drill`). Signex checks only limits a written rule sets, not the setup's smallest sizes, so the board-wide rule is also a line of the project's DRC rule text: `rule track_<name> on track require width >= <min> and width <= <max> then error`, `rule via_<name> on via require diameter >= <min> and drill >= <min> then error`, `rule hole_<name> on hole require diameter >= <min> and diameter <= <max> then error`. A setup value equal to Signex's default writes the same board and is said (`pcb.rule_default`).
- **Scoped:** each rule above the board-wide one for a net or a class becomes a line with `when net == "<net>"` or `when class == "<class>"`. A width rule's value on one copper layer of the board, where it differs from the rule's own, becomes a line of its own with `and layer == <layer>` (a layer the board does not have is left out). A class rule's preferred width and via size become the net class's (`trace_width`, `via_diameter`, `via_drill`); a net rule's are not carried (`pcb.rule_preferred_unheld`), nor a width rule's preferred width on one layer.
- **Not carried:** a via rule's largest diameter or drill (`pcb.via_rule_max`), a hole size rule in percent of the land (`pcb.hole_rule_percent`), a rule's minimum above its maximum, which the rule text refuses (`pcb.rule_min_above_max`), and a value that does not read (`pcb.rule_value_unread`). A limit written as 0 writes no limit: a hole size bound of 0 is not checked in the source, and a width or via limit of 0 is read the same way (`docs/FORMAT_NOTES.md`, open). A hole size rule whose `ABSOLUTEVALUES` does not read is not carried (`pcb.rule_value_unread`). Widths from an impedance profile are not carried; the rule's written widths are (`pcb.rule_impedance`). A disabled rule for a net or a class is written as `disabled rule ...`, with its lines for one layer; a disabled board-wide rule is said (`pcb.rule_disabled`).
- **Where Signex differs:** Signex takes each limit apart from the most specific written rule that sets it (the net's own, then its class, the one the project lists first, then the board-wide one; a line for one layer above the rule's own line), the strictest among equals. Each way the board's nets (and copper of no net) read is compared on each layer a rule names and elsewhere: where Signex asks more than the rule the source applies it is said as stricter (`pcb.rule_stricter`), where less as looser (`pcb.rule_looser`), once for each limit, rule the source applies and rule Signex applies. Examples: a net rule below a class rule holding the net takes the net's own; a net rule with a smallest width or hole of 0 takes the board-wide one's. A limit written as 0 is compared as no limit; one the source rule does not hold otherwise is not compared, as its value is not known (a via rule's missing size has no known default). Nets the source checks with a hole size rule in percent, or one whose `ABSOLUTEVALUES` does not read, take, in Signex, each limit from the next absolute rule, or none (`pcb.hole_rule_percent_replaced`).
- **Known limit, slots:** the source checks a slot's length against the absolute hole size limits too; Signex checks the hole's diameter only, so a slot longer than the largest hole is not found.
- **A board imported alone** keeps the board setup values but has no project for the rule lines: once per board, the count of lines (with the spacing and height rules', below) and that Signex does not check the setup's smallest sizes yet are said (`pcb.rule_no_project`).

### Spacing and height rules

The board's enabled `HoleToHoleClearance`, `MinimumSolderMaskSliver`, `SilkToSilkClearance`, `ComponentClearance` and `Height` (also `MaxMinHeight`) rules (#155), each kind read by priority, first match. The board setup has no field for them, so each carried rule is a line of the project's DRC rule text; a board imported alone counts them in `pcb.rule_no_project`. A rule whose `ENABLED` or `PRIORITY` does not read is not carried (`pcb.rule_uncertain`); one below a rule for the same objects, or below the board-wide one, never applies (`pcb.rule_shadowed`). Fields: `docs/FORMAT_NOTES.md`, "Design rules".

- **Hole to hole:** `GAP` (10 mil when absent) becomes `rule hole_<name> on hole require spacing >= <gap> then error`. `ALLOWSTACKEDMICROVIAS` is said (`pcb.hole_spacing_stacked`): Signex has no such exemption. **Known limit:** the source does not check holes whose layer spans do not overlap (blind and buried vias on different layers); Signex skips only holes of the same object, so it is stricter there.
- **Solder mask sliver:** `MINSOLDERMASKWIDTH` becomes `on mask require sliver >= <width>`.
- **Silk to silk:** `SILKTOSILKCLEARANCE` becomes `on silk require spacing >= <gap>`. A gap of 0 is still written: Signex's silk to silk limit at 0 still finds overlapping silk, and with no line it checks no silk.
- **Silk to solder mask** (#157): `MINSILKSCREENTOMASKGAP` becomes `on silk require pad_clearance >= <gap>`, said once per rule (`pcb.silk_mask_as_pad`): Signex measures silk to pad copper, the source to the mask opening, and `CLEARANCETOEXPOSEDCOPPER` is not carried. A gap of 0 is still written, as for silk to silk.
- **Component clearance:** its horizontal `GAP` becomes `on courtyard require spacing >= <gap>`: Signex checks it between courtyards, and its vertical gap and check mode are not carried, said once per rule (`pcb.component_clearance_courtyard`).
- **Height:** `MAXHEIGHT` becomes `on component require height <= <height>`; a rule for one side (`OnTop` / `OnTopLayer`, `OnBottom` / `OnBottomLayer`) adds `when layer == TopCopper` or `BottomCopper`. Its smallest and preferred heights are not carried (`pcb.height_rule_min`). Signex measures each part's 3D body from its library, and a part with no 3D model is not measured; that is said once per rule (`pcb.height_rule_bodies`). A side rule that writes no line (a value of 0 or one that does not read) still holds its side in the source; Signex applies the board-wide line there, which is said (`pcb.rule_side_replaced`).
- **Scopes:** Signex keeps these rules for the whole board only (a height rule also for one side), so a rule in any other scope is not carried (`pcb.rule_scoped`); the pair kinds need `All` on both sides. A value that does not read, or a missing one with no known default, is not carried (`pcb.rule_value_unread`); a value of 0 or less checks nothing and writes no line, except silk to silk (`pcb.rule_not_checked`). A disabled rule in a carried scope is written as `disabled rule ...`.

### Short circuit and unrouted net rules

The board's enabled `ShortCircuit` and `UnRoutedNet` (also `BrokenNet`) rules (#157), each kind read by priority. Signex checks both by default, so the first rule for the whole board decides only whether the check is on: a rule that checks writes nothing (`pcb.check_rule_default`, info); only a short circuit rule for the whole board with `ALLOWED` true turns the short check off in the project's DRC severities (`builtin::short` set to `off`, `pcb.check_rule_off`, info). A kind with only disabled rules is as no rule: Signex's check stays on, which may find more than the source did, never less (`pcb.check_rule_default`, info, detail `disabled`). A rule for some objects only is reported (`pcb.check_rule_scoped`): Signex checks them as the rest of the board, so shorts such a rule allows are reported in Signex. A board imported alone has no project for the severities (`pcb.check_rule_no_project`).

### Differential pair rules

The board's enabled `DiffPairsRouting` rules (#157), by priority, first match per pair class. A rule for `InDifferentialPairClass('<class>')` (second scope `All`) becomes the project's differential pair class of that name, which the schematic's pair directives name (`sch.diff_pair_*`): its gap from `MOSTFREQGAP` (with none, the one `<LAYER>_PREFGAP` on the board's copper layers), its trace width from the one `<LAYER>_PREFWIDTH` on the board's copper layers (`pcb.pair_rule_layers_differ` when those differ). Signex routes with a class's width and gap but does not check them; `MINLIMIT`, `MAXLIMIT`, `MAXUNCOUPLEDLENGTH` and the impedance profile are not carried, said once per rule (`pcb.pair_rule_class`). A rule for anything else is not carried (`pcb.rule_scoped`); a gap or width that does not read is reported (`pcb.rule_value_unread`, saying whether a value does not read or the layers differ). The first rule for a class decides it even when it gives the class no value: a lower rule for the class never applies (`pcb.rule_shadowed`). A disabled rule is reported (`pcb.rule_disabled`). A board imported alone has no project for the classes (`pcb.check_rule_no_project`).

### Plane rules

The board's enabled `PlaneConnect` (also `PowerPlaneConnectStyle`) and `PlaneClearance` (also `PowerPlaneClearance`) rules (#157) set the pours internal planes become (Internal plane, above). Per plane, the first rule by priority whose first scope is `All`, the plane's net (`InNet`) or a net class holding it (`InNetClass`), and whose second, when written, is `All`, decides; a rule above it for some objects on the plane only is reported (`pcb.plane_rule_scoped`), as the plane pour has one setting.

- **Connect:** `PLANECONNECTSTYLE` (relief when absent) Direct turns the pour's relief off; Relief turns it on with `RELIEFAIRGAP` (10 mil) as the gap and `RELIEFCONDUCTORWIDTH` (10 mil) as the spoke width. Relief entries other than Signex's 4, and `RELIEFEXPANSION`, are not carried (`pcb.plane_relief_unheld`); `PAD.` / `VIA.` fields that differ from the rule's own are reported, the pour keeping the rule's own (`pcb.plane_connect_split`); no connect is reported, Signex joining with its relief (`pcb.plane_no_connect`); a style that does not read is reported (`pcb.rule_value_unread`).
- **Clearance:** `CLEARANCE` (20 mil when absent) becomes the plane pour's own clearance. With no rule the pour follows the board's pour clearance, as before. The source measures it around another net's hole (drill grown by the clearance); another net's via or pad has no land on a plane (Removed pad and via rings, above), so Signex's pour clears from the barrel and the antipad is the same. `pcb.plane_clearance_from_land` is no longer written (#181).
- **Left as before (#181):** a plane rule for some holes only is reported, not carried (`pcb.plane_rule_scoped`); the relief's entries and expansion likewise (`pcb.plane_relief_unheld`). The source's rule that a connected hole reaching another net's area of the plane gets an antipad is not read: only a split plane has such areas, and it keeps its plane net alone (`pcb.split_plane_nets_lost`).
- A disabled plane rule is reported (`pcb.rule_disabled`).
- On a board with no internal plane the rules apply to nothing (`pcb.plane_rule_no_plane`, info).

## Output

The command converts every document of a project before it writes any of
them, so a board that is refused writes nothing. An I/O error while
writing can still leave the files written before it. A single board
(`.PcbDoc`) also reports a placement self-check in `--json`: how many
track ends land on a pad of their own net and how many only on another
net's pad (see `docs/APP_INTEGRATION.md`).

The vendored Signex crates are those of signex trunk 8ce689ca0. A board
is written with the lowest `.snxpcb` revision its content needs; a board
with a pad's own mask or paste value or a mask expansion rule other than
none needs `snxpcb/1.17`.

## Library conversion

`signex-altium-import library <input>... --output <dir>` turns `.SchLib` and
`.PcbLib` files into one Signex library (`docs/LIBRARY_FORMAT.md` in the
Signex repository is the format; `docs/APP_INTEGRATION.md` the command).

```text
<dir>/
  <name>.snxlib             manifest and one table per part class
  symbols/<name>.snxsym     one envelope per SchLib, every symbol in it
  footprints/<uuid>.snxfpt  one footprint per file (Signex reaches only
                            the first in a file)
  assets/images/<sha256>.<ext>  a symbol picture, one per content (#141)
  import-report.json, import-report.md
```

- **Ids** are derived (UUIDv5), never random. The library id comes from the
  input file names (lower case, sorted), so moving or reordering inputs keeps
  it; `--library-id` overrides it. Symbol, footprint and part ids come from
  the library id, the source library's name and the item's name; a repeated
  name inside one library adds `#2`, `#3`.
- **A source saved again** without changes gives the same library: an update keeps an envelope's text, times included, when only its own times differ.
- **Same inputs, same bytes.** Every written time is the newest
  modified time recorded in the source containers' root entries (whole
  seconds, from the input bytes, never the clock), or the Unix epoch when no
  source records one. Every primitive and part starts at version `1.0.0`. The converter writes
  through the vendored serializers and re-reads its own `.snxlib` to check it
  is canonical.
- **One part per SchLib component**, in (source path, source order). Part
  number = the component name; the second and later parts with the same name
  are `name~2`, `name~3` (report `part.pn_collision`). State `draft`. The
  parameter `designator_prefix` holds the designator's leading letters
  (`R?` gives `R`), when it has any.
- **Class** from the designator prefix, with the stock library's class keys
  and labels:

  | Prefix | Class (label) |
  |---|---|
  | `R` | `resistor` (Resistor) |
  | `C` | `capacitor` (Capacitor) |
  | `L` | `inductor` (Inductor) |
  | `D` | `diode` (Diode) |
  | `LED` | `led` (LED) |
  | `Q` | `transistor` (Transistor) |
  | `U`, `IC` | `ic` (Integrated Circuit) |
  | `J`, `P`, `CN` | `connector` (Connector) |
  | `SW`, `S` | `switch` (Switch) |
  | `Y`, `X` | `crystal` (Crystal / Oscillator) |
  | `H`, `MH` | `mechanical` (Mechanical) |
  | `FID` | `fiducial` (Fiducial) |
  | anything else, or none | `generic` (Generic) |

  One table per class used, named by the class key; the manifest declares
  every class used. Only `resistor`, `capacitor` and `inductor` have a
  parameter template today; the others use the generic template's slots.
- **Footprints** keep the footprint converter's frame: Signex's footprint
  frame has +y down, so every Altium y and angle is negated and each arc's
  start and end swap. Every footprint of every PcbLib is written; parts bind
  to them by name, case-insensitive, the first definition winning
  (`footprint.name_collision`, approximated, names both definitions). When
  the first definition was not written itself, the message says so: parts
  naming the footprint without its library are skipped.
- **Footprint binding.** A component's PCB model marked current is the
  default footprint; its other PCB models are alternates in list order. When
  none is marked current the first is the default (`part.footprint_no_current`).
  A model whose pin map the reader cannot decode (a map record with content) skips the part with `part.pin_map_unread` (`error`) rather than binding it 1:1. A model whose pin map renames pins gives `pin_map_overrides` (default) or
  the alternate's own overrides; identical pairs are not overrides. A named
  footprint that is in none of the given PcbLibs skips the **part** with
  `part.footprint_missing` (`error`). A component that names no footprint
  gets a row without one. Models of other kinds (a simulation, for example)
  are reported as `info` (`part.model_skipped`) and not imported. Pin maps are
  not decoded yet (`docs/FORMAT_NOTES.md`), so no part gets overrides from
  a file; alternates carry their footprint's version.
- **`--update`** needs the directory to hold exactly one `.snxlib`, with the
  same library id as this source gives (else the run fails and writes
  nothing). It rewrites the library in place and deletes envelopes,
  footprints and library files the source no longer has. Each symbol and
  footprint is compared with its file on disk: unchanged ones keep their
  version and times, changed ones get the next patch version and `updated` =
  now. A part keeps its lifecycle state, `released` flag and created time;
  its `symbol_version`/`footprint_version` follow the primitives, and its
  own patch version rises (with `updated` = now) when its content hash or
  either primitive version changed. A part row, symbol or footprint on disk
  that cannot be read fails the run before anything is written.
- **Integrated libraries (`.IntLib`)** contribute their embedded schematic
  and footprint libraries as if they had been given separately, under the
  `.IntLib`'s name, and their parts are `Released` (state and `released`
  flag, on symbols and footprints too). The cross-reference stream is only a
  cross-check: a different entry count or a component name it lacks is
  reported (`library.crossref_mismatch`, info). An `.IntLib` and a
  `.SchLib` or `.PcbLib` of the same name cannot be given together.
- **3D models.** A footprint's component body names a model of the library's
  model table. A STEP model becomes the footprint's `step_attachment` and a
  `[[models]]` entry in the footprint's own file (format 1.4); its hash is the
  SHA-256 of the inflated bytes. Placement: Signex turns a model about x, then
  y, then z in its own y-up frame, adds the offset, and then flips into the
  footprint's y-down frame, and Altium's placement is y-up already, so the
  offset is (`MODEL.2D.X`, `MODEL.2D.Y`, `MODEL.3D.DZ`) in mm and the rotation
  (`ROTX`, `ROTY`, `ROTZ` + `MODEL.2D.ROTATION`) in degrees, unchanged
  (`LIBRARY_FORMAT.md` 4.3 states Signex's model frame). That Altium's turn
  order equals Signex's is not verified in a 3D view; a body with two or more
  non-zero turns, a 2D rotation or a bottom-side projection is reported
  (`model.placement_approximated`). `--models-dir DIR` supplies a model a body names but the file does not hold: the file is looked up in that one folder by name (any case, also with `.step` or `.stp` added), as a plain file of at most 256 MiB charged to the run budget. `--models skip` embeds none and reports
  each (`model.skipped`, info; skipped models are not counted). A body that does not say its model is
  embedded and has no table entry names a model stored outside the file
  (`model.external`; observed in a private corpus, where no integrated
  library stored its 3D models). A model that
  is not STEP, not embedded, unreadable or missing from the table, and a
  second model on one footprint, are not written and reported as `error`
  items of kind `model`. A body without a model is reported as info.
- **Update rules.** The report's `ledger` lists each file written with its
  SHA-256. `--update` deletes a ledgered file only when it left the source
  and its bytes still match; a file a user edited stays. A target file that is
  not in the ledger and differs is never overwritten: a symbol envelope takes
  its uuid name instead, any other target stops the run before anything is
  written. A ledgered primitive that a user's row still references is kept
  (`library.kept_referenced`) and stays in the ledger. A part number a user
  row already holds stops the run. The library name is kept unless `--name`
  is given. A stale name that is the same file as a written one (another
  case, or the same inode) is never deleted. A symbol picture is ledgered
  too (#141); a stale one that a symbol file still names (one written this
  run, or one on disk that stays) is kept and stays in the ledger, and a
  picture path holding a file not in the ledger with other bytes stops the
  run before anything is written.
- **Limits.** One run inflates at most 2 GiB of embedded data, and a stream
  may not inflate to more than 200 times its size (1 MiB always allowed).
- **Not carried yet:** `.DbLib` sources, folder inputs, simulation models.
- **Completeness.** Every source component is a written part or a part item
  with severity `error`; the run fails with an internal error if the report
  does not account for every one.

### Part fields

Parameters of the component map to the part's fields. Names match without
case, spaces or underscores; a trailing number picks the pair (`Supplier 2`,
no number means 1).

| Altium parameter | Part field |
|---|---|
| `Manufacturer n`, `Manufacturer Part Number n` (also `MPN n`) | manufacturer part n; the lowest n is `primary_mpn` (status Primary), the others `alternates` (Approved) in n order. Either half alone gives a part with the other blank. |
| `Supplier n`, `Supplier Part Number n`, `Supplier Order Qty n` | supply listing n (distributor, SKU, `moq`). A supplier without a part number, or the reverse, is not imported (`part.param_ambiguous`). A quantity that is not a whole number is not imported. |
| `Datasheet` | the datasheet, unlabelled |
| `HelpURL`, `ComponentLinkNURL` | more datasheets, labelled with the parameter name, or with `ComponentLinkNDescription` when there is one. Without `Datasheet`, the first of these is the primary document and keeps its label. |
| `Description`, else the component's description | `description` |
| `Comment` | not a part field (the symbol keeps its comment) |
| a parameter the class template has a slot for (`Value`, `Tolerance`, `Power`, `Voltage`, `Current`, `Package`, `Dielectric`, `ESR`, `DCR`, `TCR`, `SRF`, `Rating`, with the usual spellings) | the slot's parameter name. A measurement slot gets a **measurement** only when the text is a number followed by a unit the slot accepts (`4.7 kOhm`, `0.1W`, `1%`, `100ppm/C`), stored in the base unit. A bare number, a bare prefix (`10k`), another unit or extra text stays text and is reported `info` (`part.param_ambiguous`). |
| every other parameter | a text parameter named as in the source |

Blank values and `*` are skipped. Control characters in a value become spaces
and a triple apostrophe becomes three typographic quotes, because the table
is a TOML literal string (`part.text_sanitized`, `info`). A repeated name
keeps the later value (`part.param_dropped`). When the class template
requires parameters the part lacks, one `info` item lists them
(`part.template_incomplete`).

## Behaviour changes

- **An inverted text keeps its saved knockout box (signex #4585).** An
  inverted TrueType text whose source box is its saved text box was drawn
  as the glyphs plus the margin. A framed one justified centre-middle or
  centre-bottom, where the knockout is measured centred on the ink, now
  carries its frame as its saved box (`inverted_box`), which Signex draws
  centred on the ink; a board with one is written as `snxpcb/1.35`.
  Board strings, designators, comments and footprint free texts alike.
  One of another justification, an unframed one, or a frame Signex does
  not draw, is drawn as before. `pcb.text_knockout_box` says how many
  boxes were carried and how many were not for their justification, in
  its message and its new details `box_carried` and
  `box_unmeasured_justification`. The vendored Signex crates moved to
  signex trunk 4371e5367. Changed tests:
  `a_saved_knockout_box_and_a_huge_margin_are_said` expects both new
  details.
- **A footprint's free text keeps its face, mirror and place (#214).** A
  footprint's own text (not its designator or comment) in a TrueType
  font was drawn in the stroke font at its saved height, centred on its
  saved position, and one mirrored other than its footprint's side was
  drawn as the side mirrors. It now keeps its family, bold, italic,
  knockout and margin, and its own mirror where that differs from the
  side (signex #4582); a measured TrueType one is sized by its cap height
  and anchored where the same string would be on the board, so its ink
  lands where the source draws it. A board with such a text is written as
  `snxpcb/1.34`; a board whose free texts set nothing keeps its bytes and
  token. Its face, size and place are counted apart, as footprint free
  texts, in `pcb.text_font_families` (detail `free_texts`),
  `pcb.text_knockout_box`, and lines of their own of
  `pcb.text_truetype_unmeasured` and `pcb.text_bold_drawn_regular`; a
  line that counts several kinds names each (for example "1 board
  string(s) and 1 footprint free text(s)").
  Report codes: `pcb.text_font_stroke` now counts barcodes only, and its
  detail is `barcodes` alone (`truetype`, `fonts`, `inverted` and
  `unknown_kinds` are gone, as no TrueType text is drawn in the stroke
  font any more); `pcb.footprint_text_mirror_differs` is gone. The
  vendored Signex crates moved to signex trunk 15098eda2 for the free
  text style. Changed tests: in `text_fonts_tests.rs`,
  `a_board_says_once_which_texts_lose_their_font` is now
  `a_board_says_once_how_many_barcodes_lose_their_font` and
  `unknown_kinds_are_said_and_barcodes_alone` is now
  `unknown_kinds_are_not_counted_and_barcodes_are`;
  `dropped_and_empty_texts_are_not_counted` counts barcodes. In
  `text_mirror_tests.rs`, `a_footprint_text_mirrored_against_its_part_is_counted`
  is now `a_footprint_text_carries_a_mirror_only_against_its_part`. In
  `text_faces_tests.rs`, `a_board_without_truetype_strings_keeps_its_output`
  uses a stroke footprint text, and `a_truetype_board_string_keeps_its_face`
  checks the stroke line's new detail. New tests in
  `footprint_free_text_tests.rs`.
- **CFF text measuring is charged as Signex charges it (#212).** The
  per-board bound on measuring CFF texts charged each draw the outline
  points its filled glyphs keep, and every refused draw the most one
  string may walk. It now charges what Signex's board bound charges the
  same draw: the points walked, which are at least as many as the kept
  ones, so a face whose curves walk many points spends the bound sooner;
  nothing for a face whose outlines do not read (no outlines, CFF2, a
  CFF table past its bounds); the most one string may walk for any other
  refusal. What a string measures as is unchanged until the bound is
  spent. The vendored Signex crates moved to signex trunk dc6dfb9e4 for
  the counted draw. No test changed.
- **A board string keeps its own mirror (#209).** A free board string
  whose mirror flag differs from its layer's side, such as an unmirrored
  logo on a bottom layer, was drawn as the side mirrors, its glyphs
  flipped about their place, and counted in
  `pcb.board_text_mirror_differs`. It now carries its flag as its own
  mirror (signex #4503), is drawn as the source draws it, and its board
  is written as `snxpcb/1.33`; the code is gone. A board whose strings
  all follow their side writes the same bytes and token as before. The
  vendored Signex crates moved to signex trunk 8ce689ca0, which also
  brings the pin pad lists; the conversion leaves those at their
  defaults. A footprint's own text (not a designator or comment)
  mirrored other than its footprint's side, drawn as the side mirrors
  with nothing said, is now counted
  (`pcb.footprint_text_mirror_differs`). Changed tests: `board_strings_mirrored_against_their_side_are_counted_once`
  (in `pcb.rs`) is now `board_strings_mirrored_against_their_side_carry_their_flag`,
  which checks each string's own mirror and that no mirror line is
  said, as the strings it counted are now carried. The tally's unit
  tests `only_a_mirror_other_than_the_side_is_counted` and
  `nothing_counted_reports_nothing` went with the tally; the four side
  and flag cases they covered are now
  `only_a_flag_other_than_the_side_is_carried`.
- **A CFF line is drawn from its face's box (#208).** A board string,
  designator or comment measured in a CFF face was placed with its first
  ink where a TrueType one's is. The source draws a CFF line's ink further
  along, by the face's box edge plus the first glyph's left side bearing,
  so on two sample boards each such line sat 0.3 to 2.7 mm short of the
  source's along its line. It is now moved by that drift, in every column
  and with or without a snap point. Changed test: `face_of` in
  `text_sizes_cff_tests.rs` now states the "H" box as the face's box (it
  stated none), so the existing CFF placement tests keep their
  expectations; the two built `Metrics` in `text_sizes_tests.rs` gain the
  new field; in `a_face_with_both_outline_kinds_is_measured_by_its_truetype_ones`
  the CFF-only face's box now starts at its shifted "H", so its check that
  it is placed elsewhere still sees the shift. New tests: `a_cff_line_is_drawn_from_its_faces_box`,
  `a_cff_lines_first_ink_is_its_drift_past_its_position`,
  `a_cff_line_with_no_ink_is_not_moved_by_its_faces_box`.
- **Board strings in a CFF face are measured (#206).** A TrueType
  board string, designator or comment whose face has CFF outlines (an
  `.otf` file) and no TrueType ones was left unmeasured (`no_outlines`)
  and kept its saved height, so Signex drew it at about 1.75 times the
  source's size on two sample boards. It is now sized and placed as a
  TrueType one, from the glyphs Signex draws. `no_outlines` now means a
  face with neither kind of outline; a CFF face Signex draws the string
  in the stroke font from is counted as `outlines_refused`. No test
  changed; `Metrics::of` now lays the line out through one routine for
  both kinds of outline.

- **A pour carries the fill the source file stored (#193).** Every
  imported pour was empty until Signex poured it at open, so its copper
  was Signex's and not the source's: on one sample board the copper of
  one layer differed from the source's by about 56 mm². A solid pour now
  carries its saved region pieces, outline and holes, as its stored
  fill, and Signex draws, exports and checks that copper until the pour
  is poured again there. A board with such a pour is written as
  `snxpcb/1.30`, so an older build opens it read-only. A hatched pour,
  a pour with no saved piece, or one whose pieces are shape-based or
  did not read is poured at open as before, and one line per board
  counts them (`pcb.pour_fill_not_carried`); a pour is carried whole or
  not at all, never with a piece missing. A pour saved as changed since
  its fill (`COPPERINVALIDATE`) carries its stored fill on purpose, as
  the source's outputs draw it, so the design rule check checks that
  stored copper until the pour is poured again.

- **Designators and comments keep their TrueType face (#203).** A
  footprint's designator or comment text in a TrueType font was written
  in the stroke font and counted in `pcb.text_font_stroke`. It now keeps
  its family, bold, italic and knockout with its margin on the
  footprint property, by the board string rules, and a board with one is
  written as `snxpcb/1.32`. Measured in a face at hand, it is sized by
  its cap height and centred where the same board string would be;
  otherwise it keeps its saved height and stroke place, and
  `pcb.text_truetype_unmeasured` counts it in a line of its own. Its
  families join the board's `pcb.text_font_families` line (detail
  `footprint_texts`), and inverted ones its `pcb.text_knockout_box`
  line. `pcb.text_font_stroke` now counts only the other footprint
  texts and barcodes. Signex counts a designator or comment on copper
  as copper of no net (signex #4383), so its design rule check, the
  pour fill and the router now meet such a text on an imported board.
  A measured board string placed from its snap point with a
  justification the format does not define is now counted in
  `pcb.text_truetype_unmeasured` as well as a framed one.
  Changed test: `only_a_shown_text_counts_as_drawn_in_the_stroke_font`
  checks the hidden comment with barcodes, as a TrueType one is no
  longer drawn in the stroke font; what it asserts is unchanged.
  Changed test: `converted_board_round_trips_and_matches_the_object_list`
  expects `simple.PcbDoc` to write the face token, since its designators
  keep Arial and Calibri, and now checks the fiducial's keepout ring by
  its two keepout tables in the file instead of by the keepout token.
  Changed golden: the legacy `simple.PcbDoc.json` gains the board's
  families line and its unmeasured-texts line (`pcb.text_font_families`,
  `pcb.text_truetype_unmeasured`).

- **A connect rule for some parts' pads goes to those pads (#200).** A
  polygon connect rule with `HasFootprint('<pattern>')` on the objects'
  side was read as a rule for some objects only: the pour passed over it
  to the next rule, and `pcb.pour_connect_scoped` named it. Each pad the
  pour joins of a part with that footprint pattern now takes the rule's
  style and relief values as its own connect style and values, where
  they differ from the pour's, and the rule is not reported. The pour
  still takes the next rule that covers all its pads. On a board where
  the rule relieves an encoder's pads above a rule that joins every pad
  directly, those pads are now relieved and the rest stay direct; such
  a board is written as `snxpcb/1.31`. A pad that meets a plane of its
  net the rule's values would join otherwise than the plane rules keeps
  following the pours (`pcb.pad_connect_plane`). `HasFootprint` on the
  pour's side is unchanged.
- **The islands of plane inside a plane void's holes are carried
  (#185).** A void region on an internal plane with holes was written as
  one solid cut, and its islands were reported as dropped. Where the
  void is a hole in the plane's pour, each of its holes is now a pour on
  the plane over the hole, with the plane pour's net, clearance and
  relief, so the plane copper the source keeps there is filled.
  `pcb.plane_void_islands_dropped` now names only the holes not carried
  (crossing the void's outline, a void kept as a keepout, a plane
  outside the stack, holes that did not read), each with its reason;
  its detail has `holes`, `not_carried` and `reasons` in place of
  `islands` and `unread` (a void whose holes did not read gives `layer`
  and `reasons` only). A plane's voids with islands are cut first, the
  larger first, so a void inside another's hole is a keepout inside the
  island whichever the file lists first.
- **Vias whose saved expansion is not the one they take are counted
  (#197).** A via that follows the solder mask rules saves an expansion
  that is only a cache of its rule's, or of the 4 mil default where no
  rule covers it. Vias whose saved value differs on a side are now
  counted once for the board, as information
  (`pcb.via_mask_cache_differs`, new). The output does not change.
- **A via no rule covers takes the default expansion (#196).** A via
  that follows the solder mask rules, with no rule covering it and its
  "tenting follows rule" byte at 0, kept its own tent bits and its saved
  expansions. It still keeps its bits, side by side, but both sides now
  take the 4 mil default, as the source does: the saved values are only
  a cache of the rule's. Such a via with no saved value, which stayed on
  the board's rule, takes the default too, and so does a via with a mode
  byte no file shows (above 2) that no rule covers, which also stayed on
  the board's rule with no saved value. Vias on their own settings,
  and those the byte opens, do not change.
- **A connect rule with the pour's own net on both sides covers the
  pour (#198).** A polygon connect rule with `InNet` of the pour's net on
  both sides was read as a rule for some objects only: the pour passed
  over it to the next rule, and `pcb.pour_connect_scoped` named it. A
  pour joins only its own net's objects, so the rule now decides for
  the pour, per object kind where it sets its values that way, and is
  not reported. A rule with another net, or a form not read, on the
  objects' side is unchanged.
- **Inverted TrueType footprint texts take their margin in their box
  (#191).** A designator or comment text in a TrueType font grew its box
  by the inverted margin only when it was not inverted, the other way
  from a board string. Its box now grows by the margin inverted or not,
  by the same margin rule as a board string's. So an inverted one placed
  from its snap point, with a margin, moves along the line by the margin
  in a left or right column, and across it in the top or bottom row,
  toward the middle of its box; a framed one is inset from its frame by
  the margin on the justified sides, as a board string is (#189). A
  centred text does not move. A non-inverted TrueType text whose margin
  is negative or over the knockout's cap no longer grows its box by it.
  Stroke texts do not move.
- **Shelved pours stay shelved (#193).** A pour saved with `SHELVED=TRUE`
  was imported as an active pour, and Signex filled it, though the source
  draws no copper for it. It is now a shelved Signex pour: its outline
  and settings are kept, and it holds no copper and clears nothing until
  it is unshelved. A board with a shelved pour is written as at least
  `snxpcb/1.9`, so an older build opens it read-only.
- **A pour's connect rule may name its net and set its style per pad
  kind (#194).** A pour took its relief from the first connect rule with
  `All` on both sides, so a rule for its own net (`InNet`) above it was
  reported and left out. Such a rule now decides for the pour, and one
  that sets its style per object kind gives the pour the style of the pad
  kind of its pads inside it. An inner-layer pour under a rule that joins
  through-hole pads directly now joins directly where it took the
  board-wide relief before. Two scope readings change with it: a rule
  for another net's pours (`InNet` of another net) was reported as
  `pcb.pour_connect_scoped` and now passes over the pour without a
  word, and a rule with `InPolygon` and `All` was reported and now
  decides for the pour.
- **A pour's own tracks and arcs are not imported (#195).** Each case:
  - A track or arc linked to a pour the import made, on that pour's
    copper layer, as a hatched pour's grid is, was imported as
    free copper beside the pour Signex fills again, so the board held
    both. It is now left out, and its mask opening is counted as a pour
    piece, as a pour's own region already was.
  - A track or arc on an internal plane is a split line, as before,
    linked or not.
  - A region linked past the board's polygons, or to one not imported
    as a pour, was left out without a word. It is now reported
    (`pcb.pour_piece_kept`, `no_pour`) and handled as a free region:
    imported as free copper, except on the multi-layer, where a free
    region stays dropped and reported. A track or arc so linked is
    imported, as before, and now reported.
  - A region linked to a pour on another layer was left out. It is now
    imported where it was saved and reported (`other_layer`); a track
    or arc so linked is imported, as before, and now reported.
  - In both cases above, the piece's paste and mask opening, which was
    counted as a pour piece and stayed closed, now opens as any free
    copper's.
  - A region, track or arc linked with `0xFFFE` (a piece of a plane's
    outline) had its mask opening counted as a pour piece. It now opens
    as any other copper's, and the region, which was left out, is now
    imported as any other region.
  - A region on a layer that is not copper, linked to a pour on that
    layer, was left out. It is now imported as any region on that layer,
    without a report; a track or arc there stays a drawing, as before.
  - A keepout stays a keepout, linked or not, as before.
- **Inverted TrueType strings start their ink at their position (#192).**
  An unframed inverted TrueType board string with no snap point had its
  pen on its stored position. The source anchors a single-line TrueType
  string by its first glyph's ink, inverted or not, so the pen now sits
  that glyph's left bearing (and any leading spaces) left of the
  position, as for a string that is not inverted. A board with such
  strings writes other positions for them, moved by that bearing along
  the line; framed and snapped strings are placed as before.
- **Justified TrueType strings are placed from their snap point
  (#190).** A TrueType board string whose justification is marked valid
  was placed from its stored position, which the source ignores for such
  a string. It is now placed from its snap point, less the offset to the
  point its justification names on its box, so a board with such strings
  writes other positions for them: a centred mirrored one on a sample
  moves about 20 mm.
- **Strings in symbol fonts are measured from their glyphs (Signex
  #4535).** A TrueType board string in a symbol font, whose only Windows
  character map is the symbol one, found no glyph for any character, so
  it was sized and placed as if it had no ink. Its glyphs are now found at
  U+F000 plus each code, as Signex draws them, so a board with such a
  string writes another position for it.
- **Inverted framed TrueType strings sit in their frame by their ink
  (#189).** An inverted framed TrueType board string was placed by its
  advance box at the frame's justified sides, with no margin, so a centred
  one was off by half the difference of its side bearings and a
  bottom-justified one sat its margin low. It now sits like any other
  framed string: by its ink across, inset by its margin. A framed line
  with no ink now takes no margin, and a margin over the knockout's cap
  (100 mm) none either. A board with such strings writes other positions
  for them and for their knockout boxes.
- **Framed TrueType board strings sit in their frame inset by their
  margin.** A framed TrueType board string that is not inverted placed its
  advance box against the frame's justified sides, so its ink sat about a
  margin (0.25 mm on the samples) nearer those sides than in the source,
  and off by a side bearing across. It now sits by its ink across and its
  cap height up, inset by the margin, so a board with such strings writes
  other positions for them. Inverted strings kept their old place until
  #189 (above). An unframed plain string that starts with a space now
  starts its first ink, not the space, at its position. Bold strings whose family has no bold
  face in the project are now counted in one line per board
  (`pcb.text_bold_drawn_regular`), a warning such a board did not have.
- **Fills on the multi-layer are copper on every signal layer (#34).** A
  fill on the multi-layer, free or a footprint's, was not imported
  (`pcb.multilayer_fill_dropped`). It is now the same fill on every
  signal layer of the stack, never on a plane, with no solder mask or
  paste opening, reported as approximated (`pcb.multilayer_fill_copper`).
- **Free copper regions keep their holes (#34).** A region's holes were
  not read: a free copper region with holes was imported as solid copper
  over them, with nothing reported, and its mask and paste openings were
  reported as not carried (`outline_not_whole`). Its holes are now read
  after its outline and carried as the zone's holes ("Fill on copper, free
  copper region" under "PCB"), and its openings are drawn, cut into
  pieces that leave the holes open. Holes that cut nothing, as pours save
  some, and bytes after the holes (now counted,
  `pcb.region_trailing_bytes`) no longer make a region "not read whole",
  so such regions in footprints and libraries are now carried where they
  were dropped. A region whose holes do not read is reported
  (`pcb.region_holes_not_cut`, reason `unread`). Keepout regions keep
  their holes, so copper may now go inside them. A plane void's holes are
  reported as not carried (`pcb.plane_void_islands_dropped`). A free
  copper or keepout region whose outline has a corner that is no number
  was carried without it silently; it is now reported
  (`pcb.region_outline_unread`). A footprint's region with real holes is
  dropped as before.
- **Openings over copper tracks and arcs (#34).** A copper track or arc
  whose mask record opens the solder mask or paste had no opening and was
  reported as not carried (`tracks`, `arcs` in
  `pcb.copper_opening_not_carried`), so the Gerbers covered it. Each such
  opening is now a line or arc drawing on its layer at the copper's width
  plus twice the expansion, with the same round ends ("Openings over copper
  regions and fills" under "PCB"); `pcb.copper_openings` counts them
  (`track_openings`, `arc_openings`) and the two not-carried counts are
  gone. One opened in Manual mode is also counted as approximated
  (`pcb.copper_opening_approximated`, `manual_unconfirmed`): its model is
  not confirmed against the source's output.
- **Board strings mirrored other than their side are reported (#187).** A
  free board string whose mirror flag differs from its layer's side, such
  as an unmirrored logo on the bottom copper or mask, was drawn as the
  side mirrors, its glyphs flipped, with nothing reported. It is drawn the
  same way and now counted once per board
  (`pcb.board_text_mirror_differs`, removed in #209).
- **Plain TrueType board strings start their ink at the position.** An
  unframed, not inverted TrueType board string was placed with its pen at
  the source's position, so its ink started one left side bearing of its
  first glyph further along the line than in the source (about 0.1 mm at
  a 1 mm cap height). The first glyph's bearing is now taken off, so a
  board with such strings writes other positions for them. Framed and
  inverted strings are placed as before.
- **Pours keep copper down to their neck width (#188).** A pour took Signex's
  default minimum thickness of 10 mil, so Signex cut copper narrower than
  that, such as slivers between two track clearances, where the source
  cuts only what is narrower than the pour's neck width (5 mil unless the
  pour sets another). A pour now sets a minimum thickness of 0, so its
  neck width alone decides. Boards whose pours keep necks under 10 mil
  fill with more copper than before; a pour with a neck width of 10 mil or
  more fills as before.
- **Turned and justified library texts are reported (#178).** A `.SchLib`
  symbol text turned or justified other than left-bottom was drawn
  unturned from its location with nothing reported. It still is, and one
  line per library now counts such visible texts
  (`symbol.text_placement_not_carried`), so a library with one has a
  warning it did not have.
- **Library components with no LibRef key are one entry per run (#177).**
  Each component a `.SchLib` header counts with no `LibRef` key, past the
  last key or between keys, was one unreadable entry with an empty name;
  each run of them is now one entry (`no LibRef key`, with its count and
  first index). Valid libraries read the same.
- **Library symbol texts keep their font's family and size (#174).** A
  `.SchLib` symbol's texts and text frames were written at 10 pt with no
  family, and nothing was reported. They now take their font's size from
  the library's font table and its family when it is not the default, and
  bold, italic, underline and a rotation they cannot hold are reported
  (`sch.text_style_not_carried`). A library with a text in a non-default
  family now writes `snxsym/v7` where it wrote an older token, which a
  Signex build before signex #4403 refuses as an unsupported format. A
  library whose texts are all in the default font at 10 pt keeps its
  bytes and token; one with texts at another size writes that size. A
  symbol whose texts change this way gets a new fingerprint in a library
  set, so a library imported before is seen as changed once.
- **An embedded font copied once is listed again near the byte limit
  (#173).** A record whose bytes an earlier record copied was refused
  (`pcb.embedded_font_skipped`, `project_limit`) when the project had
  fewer bytes left than the file. It costs no bytes, so it is now listed
  under the file already copied; with no bytes left it is still refused.
- **No land for another net's via or pad on an internal plane (#181).**
  A via or plated pad of another net than the plane's (or of no net)
  kept its ring on the plane, so Signex flashed a land there and cleared
  the plane's pour from the land's edge, where the source shows only an
  antipad grown from the hole. The plane's token is now added to such an
  item's removed rings ("Removed pad and via rings" under "PCB"), so
  Signex draws no land there and clears from the barrel; the plane's own
  net keeps its rings. Such boards write more `removed_rings` tokens, so
  a board that had none now saves as `snxpcb/1.21` or later (a 1.20 build
  opens it read-only), and reports `pcb.plane_lands_removed` in place of
  `pcb.plane_clearance_from_land`.
- **Footprint keepouts move with their footprint (#148).** A keepout of a
  placed component was a board keepout zone that stayed put when the part
  moved, turned or flipped, reported `pcb.footprint_keepout_moved`. It is
  now the footprint's own keepout, its outline in the footprint's frame,
  on the copper a board keepout would use, keeping its restriction mask
  (vias, tracks, copper areas, SMD pads, through-hole pads), so a board
  with one is written as `snxpcb/1.28`; a Signex build before footprint
  keepouts opens it read-only. A board with no footprint keepout is
  written as before. Only a keepout whose layers are not all board layers
  stays a board keepout, still reported `pcb.footprint_keepout_moved`.

- **Board keepouts keep their restrictions (#151).** A board keepout whose
  restriction mask keeps out less than everything was a keepout of all
  copper, reported `pcb.keepout_restrictions_merged`. It now keeps out
  what its mask keeps out, the same kinds a footprint's own keepout keeps
  (#148), and is not reported; a board with one is written as
  `snxpcb/1.28`. A keepout of all five kinds, or with no restriction
  field, is written as before. `pcb.keepout_restrictions_merged` is now
  said only for a mask with no known bit, whose meaning is not known;
  bits above 0x1F
  of a board keepout are said as not kept (`pcb.keepout_bits_unknown`).
  A footprint whose own pads lie inside its own keepout of their kind is
  said once (`pcb.footprint_keepout_own_pads`): Signex's check flags
  those pads.
- **TrueType board strings keep the source's size and place (#180).** A
  free TrueType board string was written with the source's height as its
  size and the source's position as its anchor, so Signex drew it about
  1.5 times too large (the height is the face's cell height, Signex's size
  its cap height) and shifted left and down (the position is the left end
  of the baseline, Signex's anchor the centre of the line). Each such
  string is now sized and placed with the metrics of the project's copy of
  its face ("Board text fonts" under "PCB"), so a board whose strings'
  faces are in the project writes other sizes and positions for them. A
  string whose face is not there, or one of several lines, keeps the old
  values and is counted in a new line (`pcb.text_truetype_unmeasured`); a
  board imported alone has no project fonts, so every TrueType string it
  has is counted. Footprint texts are not changed.
- **Removed rings of bottom-side pads (#176).** A through-hole pad of a
  part on the bottom side kept every ring, so it was drawn on each inner
  copper layer, and `pcb.removed_ring_flipped_pad` said so. Its inner
  bytes now name absolute board layers as a top-side pad's do, so its
  removed inner rings are carried ("Removed pad and via rings"); a
  removed outer ring still stays (`pcb.removed_ring_outer_pad`). The
  `pcb.removed_ring_flipped_pad` code is gone.
- **Sheet symbol fonts and body text families (#135).** A sheet symbol's
  name, file name and sheet entries were drawn at Signex's text size with
  no font, and their font's family, size, bold and italic were reported as
  lost; a symbol body's text dropped its family and reported it. Signex
  now stores them (signex #4400, #4401), so they are carried, and only an
  underline and a font rotation on a sheet symbol's text, and the family
  of a body text frame, are still reported ("Fonts" under "Schematic").
  The source size is carried for every font the sheet's table has, so
  nearly every sheet with a sheet symbol now writes `snxsch/1.19` where
  it wrote an older token; an embedding save whose body text has a
  non-default family writes `snxsch/1.20`, and a project library table
  with such a body makes the project `snxprj/1.10`. A Signex build
  before these opens such files read-only; a sheet with no sheet symbol
  and no such body text keeps its bytes and token. Legacy golden:
  `simple.SchDoc.json` loses its one warning (the size of its sheet
  symbol's texts).
- **Schematic text bold, italic and font rotation (#129).** Bold and
  italic on a sheet text and every font rotation were dropped and
  reported. Every sheet text now keeps bold and italic as its style (a
  sheet with a styled text saves under the newer schematic token, which
  older builds open read-only). A part's texts and free text now take a
  quarter-turn font rotation into their orientation; a flag, a text frame
  and a note still report it, as does a rotation between quarter turns
  ("Fonts" under "Schematic"). A port, an off-sheet connector and a power
  port's net name were written at Signex's text size (1.27 mm) and their
  font's size was reported as lost; they now take their font's size.
- **A project import carries the fonts its boards embed (#168).** The
  font files a board embeds were not read, so board strings in a font
  the build machine lacked were drawn with the stroke font. A project
  import now writes each one into `assets/fonts/`, lists it in the
  `.snxprj` font list and names them in one line
  (`pcb.embedded_fonts`, new); a record that gives no font file is
  reported and skipped (`pcb.embedded_font_skipped`,
  `pcb.embedded_fonts_unread`, new). The board's families line
  (`pcb.text_font_families`) now names only the families not copied, and
  is left out when all were. A board imported alone copies nothing, and a
  new line says how many fonts it embeds (`pcb.embedded_fonts_no_project`).
- **An open via side is written open (signex #4469).** Signex now reads a
  via side with no tenting cell as covered, where it read open before.
  The converter writes `false` for each side the source leaves open and
  nothing for a tented side, so the open and covered sides read back as
  the source has them. A board converted before this change wrote
  nothing for an open side and `true` for a tented one, so Signex now
  reads all its vias covered: convert it again to keep its open sides.
- **Board vias keep their solder mask tenting (#169).** Only a via's lock
  and keepout bits were read, so every converted via got the default
  mask settings, the same on both sides. Now each side takes the
  via's own tent bit and expansion (a via on its own settings, its
  separate bottom value and hole-edge flag too), or the tenting and
  expansion of the solder mask rule that covers it (Via solder mask
  tenting, above). A via that the source leaves open on one side now
  comes out open on that side and covered on the other. A via whose
  rule, or part of it, is not known, whose mode byte no file shows, or
  whose hole-edge flag is dropped is reported via by via
  (`pcb.via_mask_rule_unknown`, once with a count where the rules do
  not read whole; `pcb.via_mask_mode_unknown`;
  `pcb.via_mask_from_hole_dropped`; all new). `pcb.mask_rule_tenting`
  now says vias take the rule's tenting.
- **A full-stack pad's per-layer table is checked against its sizes
  (#162).** The table of per-layer rows after a full-stack pad's
  removed-ring map was not read. Its copper rows on the board's own
  layers are now compared with the sizes the pad takes from its main
  block and slots, and a row that differs, or a table that does not read,
  is reported (`pcb.pad_layer_table_unmatched`, new). The pad's copper is
  unchanged: the slots stay the source.
- **Full-stack pads keep their inner sizes (#161).** A drilled pad in the
  full stack mode kept its mid size on every inner layer, and its
  per-layer inner sizes were reported as not placed
  (`inner_sizes_differ`). Now each inner layer gets its own size by its
  mid number (Pad copper sizes by layer, above), and only a layer with no
  known size is reported. A simple or top-middle-bottom pad whose
  per-layer slots differ from its mid size is no longer reported: those
  modes do not use the slots. A simple pad now has its top size on every
  layer: a stored bottom or mid size that differs was carried and is now
  reported instead. A top-middle-bottom pad with a 0 x 0 mid size has no
  inner copper (every inner ring removed); it used to take its top size
  there, said as a size that cannot be stored.
- **Matched-length rules on a net class are carried (#163).** A
  matched-length rule whose first scope is a net class was not imported
  ("not a differential pair class"); it now becomes one skew-only length
  group of the class's nets. The refusal for any other scope now reads
  "not a differential pair class or a net class".
- **Designators and comments are drawn on the board (#160).** A
  component's designator and comment text records were skipped, so
  Signex drew no designator or comment on an imported board. Now each
  becomes the footprint's Reference or Value property with the source's
  place, turn, height, layer and shown state (Designator and comment
  texts, above). A shown designator now appears on the legend; a hidden
  one, like every comment on the corpus boards, is carried hidden. The
  `pcb.text_font_stroke` line no longer counts a hidden designator or
  comment, which neither tool draws.
- **Board clearance rules are carried (#155).** A board's clearance rules
  were read for its pours only, and every other copper kept Signex's
  default clearance; the rules were said as a kind not imported. Now the
  board-wide rule sets the board's clearance, and in a project the net
  and class rules, their object-pair values and the board's net classes
  are written to the project (Clearance rules, above), which says where
  Signex reads them differently. A board imported alone keeps only the
  board-wide value. The project's board outline clearance rule also now
  ends `then error`: without a severity the rule text did not parse, so
  a project with that rule had no rules that Signex could check. The
  detail `rule` of `pcb.edge_clearance_no_project` (a board imported
  alone) ends `then error` too.
- **Board width, via and hole size rules are carried (#155).** They were
  said as kinds not imported, and the board setup kept Signex's track and
  via sizes. Now the board-wide width and via rules set the board setup,
  and in a project every kept rule, the board-wide ones too, becomes a
  line of the project's rule text, since Signex checks only the limits a
  written rule sets; a class rule's preferred sizes go to its net class
  (Width, via and hole rules, above). A board imported alone keeps the
  setup values and says once that its rule lines have no project and that
  Signex does not check the setup's smallest sizes yet.
- **Board spacing and height rules are carried (#155).** Hole to hole,
  solder mask sliver, silk to silk, component clearance and height rules
  were said as kinds not imported. Now each board-wide one (and a height
  rule for one side) becomes a line of the project's rule text; component
  clearance is checked between courtyards (Spacing and height rules,
  above).
- **Check, pair, plane and silk to mask rules are carried (#157).**
  Short circuit, unrouted net, differential pair routing, plane connect,
  plane clearance and silk to solder mask rules were said as kinds not
  imported. Now a short circuit rule allowing shorts turns the short
  check off in the project (a kind with only disabled rules keeps
  Signex's check on), a pair class rule becomes the project's pair class
  with its width and gap, plane pours take their relief and clearance
  from the plane rules, and silk to mask becomes Signex's silk to pad
  clearance (sections above). Disabled pair and plane rules are said.
- **Pad mask lines after the netlist fix (#153).** Signex's IPC-356
  netlist reads the same openings as the mask Gerber (signex #4313), so
  `pcb.pad_netlist_mask_open` is no longer written. A custom mask shape
  face with no linked region (`pcb.pad_mask_shape_no_region`) is info:
  each such face is checked on the final pad by the rule the fabrication
  images read, and one Signex would still open is said under the new code
  `pcb.pad_mask_shape_opened`. A drilled pad's face the board opens
  (`pcb.pad_mask_shape_open`) stays a loss.

- **A removed paste opening is info (#152).** A pad whose own paste
  expansion, or the board's paste rule, takes its paste away
  (`footprint.pad_paste_removed`, `pcb.pad_paste_removed`) was reported as
  approximated. Since Signex keeps a pad's own paste value (signex #4295)
  and the pad lists no paste layer, the converted pad opens no paste
  either, as in the source, so these lines are info now; the merged line
  per footprint is unchanged. A board pad that Signex would still open
  paste on is said as a loss under the new code `pcb.pad_paste_opened`.
  Exit statuses do not change: approximated items already exit 0.

- **Parameter set flags keep their direction (#149).** A Net Parameters
  flag was always drawn pointing up; one the source turned past up was
  reported (`sch.directive_look_not_carried`, look `orientation`), and the
  source's default, pointing right, was drawn up without a word. The flag
  now points the set's way and the line is gone. Every flag not pointing
  up, the source's default included, makes the sheet at least
  `snxsch/1.15`, which a Signex build before directive looks opens
  read-only; a sheet whose flags all point up keeps its bytes and token.
  So a sheet with a Net Parameters flag left at the source's default
  (pointing right), the common case, now writes `snxsch/1.15` where it
  wrote an older token. A pair's glyph and a set folded into a blanket
  still report a turn.

- **Parameter set flags keep their colour (#147).** A parameter set's flag
  colour other than the source's default red was reported
  (`sch.directive_look_not_carried`, look `colour`) and the directive drawn
  in the theme's colour. Its Net Parameters directive and Differential Pair
  now take the colour, and the line is gone; such a sheet is written as at
  least `snxsch/1.15`, which a Signex build before directive colours opens
  read-only. A flag in the default red is converted as before. The line
  stays for a set folded into a blanket's class and for a merged pair's
  negative half in a colour other than the positive half's.

- **Board strings keep their TrueType face (#145).** A free board text in
  a TrueType font was drawn with Signex's stroke font and counted in
  `pcb.text_font_stroke`. It now keeps its family, bold, italic and, when
  inverted, its knockout and margin, so the board is written as
  `snxpcb/1.27`; a Signex build before board string faces opens such a
  board read-only. Font files are not copied: a new line names the
  families to add to the project's fonts folder
  (`pcb.text_font_families`), and one counts knockouts drawn as glyphs
  plus margin instead of the saved box (`pcb.text_knockout_box`). The
  `pcb.text_font_stroke` line now counts only footprint texts and
  barcodes, and says "footprint text(s)". A board with no TrueType board
  string keeps its output.
- **Library builds keep their symbols' pictures (#141).** A library
  build reported each symbol image as not imported (`sch.image_dropped`).
  It now writes each picture once under the library's `assets/images/`,
  named by its content, and the symbol names it as a single-library run
  does (#108). The report's record of written files lists the pictures,
  so `--update` removes one whose symbols left the source, and refuses a
  file at a picture's path that it did not write. `sch.image_dropped`
  stays for an image whose picture cannot be read.
- **Mechanical layer pairs carried on boards (#84).** A board's
  mechanical layer pairs were reported as not carried. They are now the
  board's Signex mechanical layer pairs (signex #4331), so a part changed
  to the other side in Signex swaps its drawings on them; no drawing is
  moved on import. A pair Signex cannot hold is reported with why
  (`layer.mechanical_pair_not_held`), and an assembly or courtyard pair
  for the top and bottom needs none. A board's
  `layer.mechanical_pairs_not_carried` line is gone; a library's stays,
  as a Signex footprint library holds no pairs.
- **Images in parts and library symbols (#108).** An image inside a
  placed part was dropped ("inside part U7's symbol"), and one in a
  library symbol was lost without a word. Each is now a picture of its
  symbol (signex #4367), its file under `assets/images/` named by its
  content, so a sheet with such a part is `snxsch/1.16` and a library
  with such a symbol `snxsym/v6`. Callers that write no image files
  report each as not imported (library builds did too, until #141).
  Converting a single
  `.SchLib` whose symbols hold an embedded image now also writes that
  picture under `assets/images/` beside the `.snxsym`, and the `--json`
  summary lists it after the `.snxsym` (the sample libraries
  `simple.SchLib` and `graphic-mixed.SchLib` each gain one such file).
- **Loss counts split by object kind (#136).** The single-file `--json`
  summary gave each message one count. An entry whose report items name
  their object kind now also has `kinds`, the count split by kind
  (`docs/APP_INTEGRATION.md`), so a corpus run can tell, for example, how
  many "text style not carried" lines are on net labels and how many on
  part texts. Board and library runs can carry `kinds` too, as some PCB
  codes set a detail kind (for a dimension it is the dimension kind; for
  a keepout flag or a multi-layer drop, the object). Messages and counts
  are unchanged.
- **Note colours and author (#109).** A note was drawn in the theme's
  colours and lost its author. It now keeps each colour that is not the
  source's default (black border and text, the new-note pale yellow fill;
  a fill of the paper's colour stays a border-only note) and a non-blank
  author, which makes the sheet use the format version that holds them; a
  note on the default colours with no author changes nothing there. The
  `sch.note_not_carried` line now names only what the note still loses
  (folded corner and shadow; collapsed state and word-wrap off when they
  apply) and its detail no longer lists the colours and author.
- **Harness ports of a flat design (#119).** Each signal of a harness port
  got a global label on its wire, or at the end of an added stub wire, a net
  label on it could become a global one, and a clashing name got a number;
  report codes said where. Signex now joins global harness ports by name
  itself (signex #4374), so the port stays a global label and nothing else
  is added. `sch.harness_port_labels`, `sch.harness_label_stub`,
  `sch.harness_label_on_wire`, `sch.harness_label_crossing`,
  `sch.harness_name_changed` and `sch.harness_port_unjoined` are gone;
  Signex's own design check reports a port that joins nothing.
  `sch.harness_too_deep` stays. A signal whose net has no label is now
  named by Signex (`<Type>.<path>`), not `PORT.ENTRY`, so its board net
  name (the source board's, unchanged) can differ from the schematic's.
  Two harness signals that differ only by an overline escape on different
  sheets are now reported by the project check
  (`sch.overline_names_joined`, detail `harness`).
- **Pour neck removal and island area (#110).** A pour's narrow-neck
  removal was not carried, and every board with such a pour said so; a
  board with pours that remove islands by area also said Signex measures
  an island otherwise. A pour now keeps its neck width as `neck_width`
  (signex #4371), and Signex measures an island inside its outer contour as
  the source does (signex #4322), so both lines are gone. A board whose
  pours remove dead copper now says once that Signex keeps an island
  touching its net at a single point (`pcb.pour_dead_copper_touch`); that
  was part of the neck line before. A board with a pour whose neck width
  is above 0 is written as `snxpcb/1.25`, so builds before that open it
  read-only; neck removal is on by default (5 mil), so nearly every
  imported board with a pour is now `snxpcb/1.25`.
- **A pour's own board-edge clearance (#128).** The board outline
  clearance rule's value for pours alone was not carried, and a board with
  one said so (`pcb.edge_clearance_pours`, now gone); a board imported
  alone lost the clearance on its pours too, and a rule for pours or one
  net (`InPolygon`, `InNet`) was dropped. Each pour now keeps the value of
  the first rule that covers it, for pours else its gap, as its own edge
  clearance (signex #4389), so Signex fills and checks it as the source
  does. A board with such a pour is written as `snxpcb/1.26`, so builds
  before that open it read-only. In a project that is only a board with a
  pour whose value differs from the project's edge rule; a board imported
  alone with an outline clearance above 0 always has one.
- **Courtyard strays inside the outline (#137).** Every loose courtyard
  line was reported as `footprint.courtyard_lines_drawn`, though one
  inside the outline's box (a centre cross) leaves the board's courtyard
  box as it is. Only loose lines reaching outside that box are counted
  now, and the line says how far the furthest one reaches past it
  (`outside_mm`); a footprint with none has no such line. Further closed
  outlines (`footprint.courtyard_second_outline`) follow the same rule: a
  body outline inside the courtyard box is no longer reported, one
  outside says how far. The drawings are the same.
- **Design rules said (#107).** A board's design rules other than the
  solder mask, paste and pour rules went unreported. Matched-length rules
  now become skew-only length groups (one per pair for a rule that matches
  within each pair), and every rule kind the importer does not
  read in full is reported once with its count
  (`pcb.rule_kind_not_imported`; a clearance rule too, as only pours keep
  it), as is a matched-length rule that does not become a group
  (`pcb.length_rule_not_carried`); both are *dropped*, since such a rule
  does not arrive. A board with design rules therefore reports a dropped
  item. The `library` command's exit status follows the worst item, but
  it converts libraries, which hold no design rules; the single-file
  command exits 0 whatever it reports, so the legacy `simple.PcbDoc` run
  still exits 0, and its golden gains 28 rule-kind lines.
- **Library pads' own mask and paste margins (#130).** A library pad's own
  solder mask or paste expansion was written as its margin and reported as
  kept in the library but not used on a board
  (`footprint.pad_mask_margin_board_rule`,
  `footprint.pad_paste_margin_board_rule`; about 250 lines on the corpus,
  most on BGA footprints). Since Signex #4295 a placed footprint carries
  each pad's own margins, so these two codes are gone. The written
  footprint is unchanged, and a paste opening the pad's own expansion
  removes is still reported (`footprint.pad_paste_removed`).
- **Pads on a solder mask or paste layer.** A pad of a placed footprint
  with no hole on a solder mask or paste layer became a pad with no copper
  layer that also listed the top paste and top solder mask: the board
  opened top paste and top mask where the source opens one layer only, and
  Signex gave it copper on its footprint's side. It is now a filled drawing
  of its footprint on its own layer ("Pads on a solder mask or paste layer"
  under "PCB"; `pcb.pad_opening_drawn`).
- **Removed pad and via rings (#125).** A via or through-hole pad whose
  ring the source removed on an unconnected copper layer was imported with
  every ring, so the Gerbers drew a pad there, and this was not reported. On
  three corpus boards this was 2717 rings on 1160 vias. They are now
  carried as the item's removed rings. What Signex cannot hold is reported
  ("Removed pad and via rings" under "PCB").
- **Board text fonts (#126).** Board texts in a TrueType font, inverted
  TrueType texts and barcodes were drawn with Signex's stroke font, and
  this was not reported. One line per board now says how many there are,
  with the fonts (`pcb.text_font_stroke`). How the texts are drawn is
  unchanged.
- **Openings over copper regions and fills (#132).** A copper region or
  fill whose mask record opens the solder mask or paste had copper but no
  opening, so the Gerbers covered it. On one corpus board this was a
  footprint copper region whose reference opens paste on its outline and
  mask 4 mil wider. Each such opening is now a filled drawing on its
  layer ("Openings over copper regions and fills" under "PCB").

- **Pour rules (#123).** A polygon pour deferred to the board's clearance
  (Signex's 0.2 mm when the board sets none) and joined pads of its net
  with Signex's default relief (0.508 mm air gap, 0.254 mm spokes),
  whatever the source's rules said, and the board outline clearance was
  dropped, none of it reported. A pour now takes its clearance from the
  board's clearance rule (the polygon pair values where the rule lists
  them) and its connection from the connect rule (Direct: no relief;
  Relief: the rule's air gap and spoke width). A project import writes the
  board outline clearance as its edge rule. What the pour or the project
  cannot hold is reported ("Pour rules" under "PCB").

- **Filled board shapes (#113).** A fill or plain region outside a
  footprint on a layer that is not copper was drawn as an outline, as
  the board format had no filled drawing, and reported
  (`pcb.opening_fill_outline` on mask and paste,
  `pcb.board_fill_outline` elsewhere). Signex now fills a board drawing
  (signex #4324), so it is a filled drawing: a mask or paste opening, a
  silkscreen block. Only on the board outline or margin layer, which
  Signex draws as lines, does it stay an outline, still reported as
  `pcb.board_fill_outline`; `pcb.opening_fill_outline` is gone. A board
  with a filled drawing is written as `snxpcb/1.23`, so builds before
  that open it read-only.
- **Report texts (#116).** A pad whose own paste value is the format's
  no-paste value (-99999 mil, or -1000 mm and below) read as a length,
  "their own paste expansion (-2539.9746 mm) removes it"; it now reads
  "(no paste)", and a footprint with both shows "(no paste, -1.016 mm)".
  A real negative expansion keeps its length. The note that the embedded
  stack description names the stack rows in another order (the rows are
  used) is now its own info line, `pcb.stack_description_order`, not an
  approximated `pcb.stack_note`.
- **Courtyard lines kept as drawings (#114).** Courtyard lines outside a
  library footprint's largest closed outline were dropped
  (`footprint.courtyard_segments_dropped`). They are now kept as drawings
  on their courtyard layer, not part of the courtyard outline (on a board
  the courtyard box includes them): a line stays a line, a region or fill
  a filled polygon, an arc whole an arc, and the loose ones are reported
  as `footprint.courtyard_lines_drawn`, each further closed loop as
  `footprint.courtyard_second_outline`; the old code is gone. A footprint
  that gains such drawings is written as `snxfpt/1.7`, which older builds
  refuse by name (as for the other layers of #3133).
- **Free pads are board primitives (#112).** A free pad (a pad in no
  component) was imported into a footprint of its own, `import:free-pad`,
  at the pad's position, and reported once
  (`pcb.free_pad_holder`). It is now a free pad of the board (the
  `[free]` section), holding its board position and turn directly, with
  its net, layers and shape as before; no holder footprint is written and
  the report line is gone. The pad's id is still derived from its place in
  the file. The importer's own checks (a track end on a pad) count free
  pads where they sit. Exception: a `[free]` pad has no key for a pad's
  own mask or paste value or thermal values, and a board holding one
  would not save, so a free pad with such a value stays in its own
  footprint, reported once (`pcb.free_pad_kept_in_holder`, approximated;
  detail `pad` and `reasons`). A pad whose shape the format cannot save
  is kept there too and its reason says so, but the board still does
  not save: a footprint pad of that shape is refused the same way.
- **Image borders (#108).** A bordered image's width and colour were
  never read, so a thick or coloured border became Signex's plain line
  without a word. Both are read now, and a border that sets either is
  reported (`sch.image_border_style`).
- **Parameter-set looks (#102).** Every parameter set was reported once
  ("parameter set imported as a directive without its flag's
  orientation, style, colour or label", `sch.directive_not_carried`),
  before its kind was known and whether or not a look was set. Each look
  that is set away from the source's default and has no home in Signex
  is now its own line (`sch.directive_look_not_carried`: direction,
  colour, tiny style, label), judged by what the set became; a set at
  its defaults, a pair set's style and label, and a label equal to the
  class are not reported. A visible pair class on a Net Parameters flag
  now sets `show_on_flag` instead of being reported as dropped text. The
  legacy goldens do not change.

- **Footprints in repeated channels linked (#94).** A footprint whose
  saved part path ran through a repeated sheet was never linked
  (`pcb.part_link_channel`, "Signex has no repeated sheets"). It now links
  to its channel occurrence, by the channel value in the path and the
  project's `NewIndexingOfSheetSymbols` (row "Link to the schematic
  part"). `pcb.part_link_channel` now says only the channels Signex cannot
  tell apart: a repeat form only one side reads, or two repeats of one
  name placing one sheet. A path with a digit-led segment that names
  nothing is now `pcb.part_link_path_broken`. `CHANNELOFFSET` stays
  unused. The project file's `NewIndexingOfSheetSymbols` is now read
  (`prj::Project::new_indexing_of_sheet_symbols`), and
  `PartIndex::build` takes it. Changed test:
  `part_links::tests::a_repeated_channel_is_not_linked` is now
  `two_channels_link_by_path`: its two channel paths now link instead of
  being refused. The legacy goldens do not change.

- **Comment `=Value` and other references (#100).** A placed part's
  value from `=Value` was answered by a sheet or project `Value` when the
  part had none of its own; the part's value now takes its own `Value`
  only, as the source's compiled value, so such a part gets no value and
  is reported. Its other fields and drawn texts still read the sheet's
  and the project's `Value`. `=Description` now reads the component's
  own description after its parameters and before the sheet's. The "no
  value yet" report is one line per library or sheet naming its symbols
  or parts, the units of one part once ("3 parts have no value yet
  (...): U1, U2, U3"); it was one line per symbol or part ("Comment is
  =Value and the part has no Value; its value is left empty"). Other
  unresolved references keep their warning. The legacy goldens do not
  change.

- **Board dimensions (#97, #83).** A board's dimensions were skipped
  without a word. Linear dimensions along a quarter turn or their own
  points and radial ones are now imported, on their layer, Mechanical 17
  and up included; the rest is reported (`pcb.dimension_dropped`), with
  lost looks said once per kind (`pcb.dimension_look`) and disputed
  layers said (`pcb.dimension_layer_disagrees`). A dimension on copper,
  the multi-layer or the drill guide is reported, never placed. A
  dimension storage that does not read no longer fails the board: it is
  reported once, as is one cut short. The legacy goldens do not change:
  the sample board has no dimensions.
- **Footprints linked to their schematic parts (#94).** A project
  import's footprints had no `schematic_link`. Each now gets one from its
  saved part path, else the part's own id, else its saved designator (row
  "Link to the schematic part"). What is not linked is reported, one line
  per reason with the footprints named: `pcb.part_link_ambiguous`,
  `pcb.part_link_channel`, `pcb.part_link_missing`; a saved path that
  names no part is said too (`pcb.part_link_path_broken`); a link found by the
  part's own id or designator alone is said too (`pcb.part_link_by_leaf`,
  `pcb.part_link_by_designator`, info). Single-file imports and the
  legacy goldens do not change. Symbol and child-sheet ids are now given
  by `sch::symbol_ids` and `sch::child_sheet_ids`, the same ids as
  before.
- **Schematic images (#92).** An embedded image on a sheet was dropped
  ("embedded image not imported"). It is now placed, with its picture
  written under `assets/images/` (see "Images" above); what cannot be
  carried is reported under the new codes `sch.image_linked`,
  `sch.image_preview` and `sch.image_rotation_dropped`, and
  `sch.image_dropped` now says why. An image of the sheet template is its
  artwork and is no longer reported, as the rest of the template is not.
  `sch::convert` keeps its signature and leaves the images out, each
  reported; `sch::convert_with_images` returns the files. The CLI's JSON
  summary has a `kept` list when an image file was already there.
  Legacy golden: `simple.SchDoc.json` loses its one warning ("embedded
  image not imported"): the sample's logo is owned by its template.
- **One report line per footprint for repeated pad lines (#91).** A pad
  whose own paste expansion removes its paste opening, and a library
  pad's own solder mask or paste expansion that a board does not use,
  were reported once per pad ("pad 1 has no paste opening: its own paste
  expansion is -9 mm"). They are now one item per library footprint, or
  per placed footprint on a board, worded "footprint U1: pads 1, 2 have
  no paste opening: their own paste expansion (-100, -9 mm) removes it"
  (up to eight pads named, then "and N more"; one pad in the singular),
  with every pad and the distinct values in the detail. A placed
  footprint is named by its reference, else its footprint name. The
  summary's `count` still counts every pad (detail `items`). The
  severities do not change: all stay `approximated` (whether the source
  also has no opening is not shown by the samples). Legacy goldens:
  `simple.PcbDoc.json`'s two lines now name their footprints ("footprint
  TPS180: pad 1 has no paste opening: its own paste expansion (-100 mm)
  removes it", and FID90X190's at -9 mm), and `Simple.PcbLib.json`'s mask
  line names "footprint Pads Combined" and its 0.05 mm.
- **Ids from source ids.** Every footprint, placed symbol, power port and
  child sheet got a fresh random id, so each re-import of a document
  changed them all, and each board component's unique id was reported
  dropped (`pcb.component_uid_dropped`, once per component). Their ids
  now derive from the document's key and the source's own ids, so a
  re-import keeps them; renaming or moving a document gives new ids, and
  a document in a sub-folder of its project gets other ids converted
  alone than in the project (its key is then its file name). The per-component
  report is gone: the unique id is now kept as the footprint's id. In its
  place, `pcb.source_id_fallback` / `sch.source_id_fallback` say once per
  document how many items had no source id of their own. The legacy
  `simple.PcbDoc.json` golden loses its "source-tool component unique id
  dropped" line. No schematic link is set yet.
- **Layer stack from the indexed rows (#86).** The copper stack was read
  from the legacy `LAYER<n>NEXT` chain only, whose bytes end at Mid 30 and
  Plane 16, and a chain that broke off was closed with Bottom. It is now
  read from the newest row family present (V9, V8, legacy), so Mid 31 and
  up and Plane 17 and up in the rows are stack layers, not
  `UnmappedMid<m>` / `UnmappedPlane<m>`. A stack that does not run from
  Top to Bottom (a legacy chain that breaks off, rows with no Bottom row)
  or a chain that loops is refused, and the board is read as two layers,
  so no copper merges into the bottom layer. Where the rows give
  thickness, a height for every dielectric and Top-to-Bottom copper,
  the board now carries the source's stack (`[stackup]`), and its thickness is the stack's total, not the default
  1.6 mm (the sample board: about 0.41 mm). A report line says which
  family was read and how many copper layers it holds. The sample boards'
  copper order is unchanged; the legacy `simple.PcbDoc.json` golden gains
  the "layer stack read from the V9 rows: 2 copper layer(s)" line.
- **Copper layers past the byte (#82).** Copper on Mid 31 and up or Plane
  17 and up was read as Mid 30 or Plane 16 (the format stores those
  layers' bytes for them), so it joined that real copper layer. It is now
  on `UnmappedMid<m>` / `UnmappedPlane<m>` and reported (Signex leaves it
  out of fabrication, DRC and connectivity until the layer is assigned);
  on Plane 17 and up, split lines are dropped and fills or solid regions
  are voids (keepouts), as on a plane outside the stack. A library
  refuses it as other inner copper. A side id that names another signal or plane
  layer than the item's byte is now reported too (`layer.id_disagrees`,
  which named mechanical ids only).
- **Mechanical layers past 16 (#80).** Every item on Mechanical 17 or
  above was read as Mechanical 16 (the format stores that layer's byte
  for them), so it landed on Mechanical16 with Mechanical 16's name and
  kind. Items are now on their own `MechanicalN` up to 32, named and typed
  from the header rows and the layer-kind table (whose entries past 16
  were dropped before); a named layer 17 to 32 is listed in the board's
  layer table. Past 32, unless its kind or name makes it a courtyard,
  assembly or outline layer, a board item is on `UnmappedMechanical<n>`
  and a footprint graphic is dropped, each layer reported. A text layer
  name of any mechanical number is read (`MECHANICAL250` was refused):
  a polygon or component whose `LAYER` is `MECHANICAL<n>` with n above
  16 fell back to the top layer and is now on Mechanical n. No
  sample golden moves: the samples' items past 16 are none, and their
  header names 17 to 32 only by default.
- **Footprint graphics on mechanical layers (signex #3133).** A library
  footprint's lines, arcs, text, regions and fills on a mechanical layer,
  the drill drawing or notes (and its lines, arcs and text on solder mask
  or paste) were dropped and reported "graphic on <layer> dropped: Signex
  footprints have no such layer yet (signex #3133)". They are now the
  footprint's layer graphics on that layer, written as `snxfpt/1.7` or
  later. Only a layer Signex does not know or the board outline or margin
  is still reported, as "graphic on <layer> dropped: <why>" ("no such
  layer", "a footprint does not draw the board's edge"). A keepout track,
  arc or text off copper (flagged, or on the keep-out layer) is never
  drawn, on silkscreen and fab included, where it was drawn before; it is
  reported (`footprint.keepout_line_dropped`). A named outline (kind 2)
  or cavity (kind 4) region kept the whole footprint from being written;
  it is now left out and said, and the footprint is written.
- **Mechanical layers in the board's layer table (signex #3133).** A
  converted board listed its copper layers only, so Signex did not count
  its mechanical layers as the board's and named them as missing when a
  footprint was placed. Each mechanical layer an item is on, or that the
  source names in its own words, is now a row after the copper, with the
  source's name as its display name. Copper rows keep their ids and
  order.
- **Notes, parameter sets and blankets (#78).** Notes (209), parameter
  sets (43) and blankets (225) were each reported as "schematic record
  type N not imported", and the parameters a set owns were dropped with no
  report. Notes are now framed rich text notes, sets Differential Pair or
  Net Parameters directives (a pair's two sets one directive when their
  nets name the two halves), and blankets Net Blankets; what each loses is
  reported. A parameter whose owner keeps none (a pin's, other than its
  `PinUniqueId`; the sheet record's) is now reported by the owner's type. In
  a library symbol these records are now reported, and a set's parameters
  no longer become the symbol's.
- **Copper arcs (#76).** A copper arc was cut into straight track
  segments, 10° per chord, always reported (`pcb.copper_arc_flattened`).
  It is now a Signex board arc of its net and width, a full circle two
  half arcs, and so is a nearly full arc whose ends meet once rounded to
  10 nm. Only an arc with no radius, two points that are one after that
  rounding (or three on a line), or a layer Signex does not have is
  still cut, reported with the reason. The
  board's track-end check counts each copper arc's two ends.
- **Pour island removal (#3).** A pour kept every island of its fill.
  It now takes the source's settings: islands touching no copper of its
  net are dropped unless the source turns that off, and islands under
  the source's area limit (2500 mil² unless set) are dropped too.
- **Keepout restrictions (#3).** Every keepout was reported as having its
  per-object restrictions merged into an all-copper keepout. The mask is
  now read, and only a keepout that keeps less than everything clear (or
  has unknown bits) is reported; on the sample board, whose keepout ring
  blocks everything, the line is gone. A track, arc, fill or region is a
  keepout only when its keepout flag byte is exactly 2, as the format
  stores it.
- **Turned pads (#3).** A pad turned against its footprint kept quarter
  turns only, as a width/height swap, and any other turn was dropped
  (`pcb.pad_rotation_dropped`). Its turn is now written as the pad's own
  rotation, whatever the angle, and its sizes stay unswapped.
- **Keepout arcs (#3).** A keepout arc was one thin keepout per 10° chord
  on each layer, 36 for a full circle, so a board-edge keepout on a
  many-layer board became thousands of zones. It is now one zone per
  layer, the band about the arc, and a full circle two half rings.
- **Plane voids and pullback (#3).** A fill or region on an internal
  plane was a keepout zone on it, which DRC and the router read as more
  than the source's void; one strictly inside the plane is now a hole in
  its pour, and only one at the edge or meeting another stays a keepout
  (reported). The pullback, which came closer than set at the outline's
  inner corners and was not applied around cutouts, now holds at both:
  inner corners are rounded, and each through cutout, grown by the
  pullback, is a hole in the plane.
- **Keepouts on the multi-layer (#73).** A keepout area, line or arc on
  the multi-layer was not imported, as on a non-copper layer
  (`pcb.keepout_non_copper`). The source keeps it clear on all copper, so
  it is now a keepout zone on every copper layer of the board, as one on
  the keep-out layer is.
- **Tracks, arcs, texts and pours on the multi-layer (#68).** They were
  written on top copper alone, with no report: copper the source does not
  have on that side. They are now not imported and reported
  (`pcb.multilayer_item_dropped`), as fills there are.
- **Self-crossing copper in a footprint (#63).** A footprint copper region
  whose outline crosses itself or folds back was dropped. It is now cut
  into simple polygons, each the footprint's copper or board copper by the
  net rule, reported (`pcb.footprint_region_split`); only an outline that
  curls over its own area is still dropped, as the source's fill rule for
  it is not known.
- **Overlined names joined across sheets (#65).** Two global names on
  different sheets of a project that are one name when written (`N\` and
  `N\\`, both `_~N~_`) were joined with no report. They are now reported
  once, naming each name's sheets (`sch.overline_names_joined`).
- **Copper next to a region-shaped pad (#61).** A footprint's copper was
  tested against such a pad's source shape, and before or after the pad
  was shaped depending on the order of the regions. It is now tested
  against the custom outline the pad gets, after every pad is shaped, as
  Signex gives the copper its net.
- **Fills on the multi-layer (#60).** A free one became a board outline on
  the top copper, a footprint's a filled drawing there: top-side copper the
  source does not have, with no report. Both are now not imported and
  reported (`pcb.multilayer_fill_dropped`), as plain regions there are.
- **Harness signal labels on a stub (#31).** Where a signal's net has no
  loose end, its global label went on the entry, along its wire. It now
  goes at the end of a short stub wire from a clear point of the net
  (`sch.harness_label_stub`), and only else on the entry, reported
  (`sch.harness_label_on_wire`). No longer since #119: no signal label is
  added.
- **Port ends (#31).** On a sheet in metric units a port end touches what
  lies within 2 mil of it, as in the source (0.5 mil, as before, in
  imperial units), and the label is placed on the point the end touched,
  or on the line whose middle it touched.
  A near miss is reported (`sch.port_end_unmatched`).
- **Overlined names (#30).** A name with backslashes (`E\N\`) was written
  with them, so Signex showed them. It is now written in overbar markup
  (`_~EN~_`), on every kind of name that makes a net and on pin names, so
  both ends of a net keep one name. Board net names, and the pads and pours
  on them, are written the same way, so `E\N\` becomes `_~EN~_` also on a
  board converted on its own; a rule's `InNet` scope still matches the
  source name.
- **Grouped pin numbers (#30).** A pin whose designator lists pads (`1,10`)
  was written with that number, which no pad has, so the netlist named an
  unknown pin and the pads got no net. It is now one stacked pin per pad,
  the first drawn, reported (`sch.pin_numbers_split`,
  `symbol.pin_numbers_split`).
- **Joins on the middle of a wire (#28).** A wire end or bend point, a shown
  pin's end or a power port on the middle of a wire with no junction was
  written as it is, so Signex split the net there or left the pin or port
  unconnected. It now gets a junction, as the source joins it there,
  reported as info (`sch.junction_added`). A wire end on a crossing joins all
  three wires; a harness entry there is no longer reported as a crossing
  (`sch.harness_entry_crossing`). Sheets whose every such point already has
  a junction convert as before.
- **A Comment of `=Value` with no Value (#56).** It was kept as the text
  `=Value`, which Signex reads as an expression on the part's own value, and
  reported as an unresolved reference. A library symbol now keeps the default
  comment and a placed part takes its value from the other rules, else none;
  each is reported as info (`symbol.comment_value_unset`,
  `sch.comment_value_unset`).
- **Regions by kind (#58).** A placed footprint's region on silkscreen,
  fab, courtyard or a mechanical layer is its filled drawing, and its board
  cutout its own cutout; both move with the part (before, not imported).
  Its copper region or fill not linked to a pad is its copper drawing when
  Signex gives that drawing the region's net (before, board copper). A
  polygon cutout on copper is a pour cutout (before, not imported), and a
  free plain region off copper a board outline, as a free fill. Named
  outlines are info, not losses; every other region not imported says why.
  New codes: `pcb.footprint_cutout`, `pcb.footprint_pour_cutout_board`,
  `pcb.region_not_drawn`.
- **`~n` part numbers.** A repeated key gets `~2`, `~3` in a fixed order that
  does not depend on the database's physical row order (a compacted
  database reorders rows): rows are ordered by key and then by every cell,
  tables by name. A generated number is reserved, so it cannot collide with a
  later source name.
- A schematic library component whose storage cannot be read is skipped and
  reported (`symbol.unreadable`); it no longer fails the whole library.
- The single-file warning for a footprint graphic on a layer with no list now
  reads "graphic on <layer> dropped: Signex footprints have no such layer yet
  (signex #3133)" (the `--json` summary message changed; the code and the
  count did not).
- Footprint pads carry the library format's named layer tokens (`Top Layer|Top
  Solder|Top Paste`, ...), not the editor's (`F.Cu`, ...), in every
  `.snxfpt` this tool writes, the single-file `.PcbLib` conversion included:
  the editor spelling made a footprint unplaceable on a board.
- Parameter references with a quoted name resolve, chains of references are
  followed, and library symbols, part fields and text drawn in a symbol
  resolve too. Those kept the raw text before.
- Signal harnesses are imported. On a flat design this added global labels
  (no longer since #119).
- A record of the main stream whose owner is in the harness stream
  (`OwnerIndexAdditionalList=T`) is reported as `sch.record_dropped`. Its
  owner index was looked up in the main stream before, which could give the
  record to an unrelated object.
- A wire or other run of points has at most as many points as its record has
  keys. `LocationCount` was taken as it was before, and points beyond the
  record's own were read as (0, 0).
- A library parameter whose reference resolves to a blank value or `*` is left
  out, as one that says so itself always was. Its reference was kept before.
- The units of a part get one value, and an existing `SourceValue` field is
  kept beside the hidden value.
- Objects that touch at a point halfway between two micrometres are joined.
- A part whose visible `Comment` differs from its hidden `Value` takes the
  `Comment` as its value, in the BOM too. The value was the hidden one before;
  it is now in the field `SourceValue`, and the part is reported.
- A part's value text is visible when the source shows it through `Comment`.
- Text of turned and mirrored parts, vertical net labels and notes, and the
  flags of ports and off-sheet connectors point and sit as in the source. A
  symbol with text in its body may get more numbered variants (`import:R~2`),
  one per placement.
- Other parameters visible on the source sheet are reported.
- Sheet entries between two 100-mil steps land at their own height; the
  fraction was ignored before.
- Board pads and footprint areas (#34):
  - A surface pad whose own paste or solder mask expansion takes the opening
    away no longer lists its paste or mask layer. Before, every surface pad
    listed both.
  - A copper region inside a placed footprint that states `KIND=0`, is read
    whole and has a simple outline becomes solid board copper (a zone). It
    was dropped before. A copper fill of a placed footprint was board copper
    before too; it is now reported.
  - A fill of a placed footprint on a non-copper layer is a filled drawing of
    that footprint. It was an unfilled board drawing before.
  - A region linked to a pad gives that pad its custom outline, and mask and
    paste regions of a placed footprint are filled footprint drawings; both
    were dropped before.
  - The single-file `--json` summary gains warnings: each pad whose own
    expansion removes its paste or mask opening (`pcb.pad_paste_removed`,
    `pcb.pad_mask_removed`; the sample board `simple.PcbDoc` now lists two),
    and the new `pcb.*` items in "Report codes".
- Board mask and paste expansion (#34, gaps 2 and 3):
  - A board pad carries its own mask and paste values (Manual mode) as
    lengths, and the board carries its whole-board solder mask and paste
    expansion rules as its value rule. Before, every opening was the size
    of its copper. Such a board is written as `snxpcb/1.17`, so older
    Signex builds open it read-only; the sample board `simple.PcbDoc` now
    is, with a 0.1016 mm mask rule.
  - A pad that lists no mask or paste layer, because its own values
    remove both or because it is drilled, now opens nothing, as in the
    source. Before, fabrication opened both. The two codes that said so,
    `pcb.pad_no_opening` and `pcb.pad_hole_mask_kept`, are no longer
    written; a drilled pad whose own value removes its mask opening is
    reported as `pcb.pad_mask_removed`, as a surface pad is, once per face.
  - A pad mode byte of 0 is read as following the rule, as 1 is, and is
    not reported pad by pad, on a board or in a library footprint:
    `footprint.pad_mode_zero` is no longer written, and the single-file
    `--json` summary of `Simple.PcbLib` loses its one such warning. That
    mode 0 follows the rule is assumed, not yet proven from a sample.
    Where narrower mask or paste rules apply, or the rules do not read, a
    pad in mode 1 takes the value the board's rules gave it at the last
    save, unless it is the board's value; pads left with no saved value
    to take (mode 0, or none that reads) are counted. Otherwise a saved
    value that differs from the board's is reported. A
    mask or paste rule whose first scope is `All` is board-wide whatever
    its second scope.
  - New codes: `pcb.pad_mode_unknown`, `pcb.rule_cache_used`,
    `pcb.rule_cache_missing`, `pcb.rule_cache_differs`,
    `pcb.pad_netlist_mask_open`,
    `pcb.mask_rule_scoped`, `pcb.mask_rule_none`, `pcb.mask_rule_tenting`,
    `pcb.mask_rule_unread`, `pcb.rules_unread`. A rules stream that does
    not read no longer fails the board; it is reported as
    `pcb.rules_unread`.
    The single-file `--json` summary of `simple.PcbDoc` is unchanged: its
    two rules cover the whole board, its pads' modes are 1 or 2, and its
    two pads in mode 1 saved the board's values (4 mil mask, 0 paste).
- Scoped rules (#50): on a board with narrower solder mask or paste
  rules, each pad that follows the rules now takes the value, tenting
  and paste sizing of the rule that covers it, read from the rules'
  scope expressions; before, every such pad took its saved value. A pad
  whose rule is not known (a skipped rule) still takes its saved value.
  `pcb.mask_rule_scoped` now counts those pads, not the rules; the rules
  are counted by `pcb.mask_rule_narrower`. New codes:
  `pcb.mask_rule_narrower`, `pcb.rule_scope_chosen`,
  `pcb.rule_scope_skipped`; `pcb.mask_rule_tenting_unread`,
  `pcb.paste_rule_field_unread` and `pcb.mask_rule_bottom_unheld` are
  also said per narrower rule (`scoped_rule`). The sample board's rules
  cover the whole board, so its output does not change.
- Classes in scopes (#55): the board's net, component and pad classes
  are read, so rules scoped by `InNetClass`, `InComponentClass` or
  `InPadClass` decide their pads (before, they were skipped and the pads
  kept their saved values); a class's members a pad cannot know (a
  computed component class, a blank designator, a free pad's pad class,
  an unlisted net or component) still skip. New codes:
  `pcb.classes_unread`, `pcb.class_unnamed`.
- Rule fields (#50), on every board: `ENABLED` reads `YES`/`NO` (any
  case) as enabled/disabled (before, only `T`/`TRUE`/`1` read as
  enabled, anything else as disabled), also for the saved-tenting and
  paste-sizing checks; a real `PRIORITY` is truncated (2.9 is 2; before,
  a non-integer ranked last); `RULEKIND` is compared trimmed. A
  board-wide rule whose `PRIORITY` is missing, 0 or not a number is no
  longer the board's rule: with no other, the board has none
  (`pcb.mask_rule_none`), is scoped, and its pads keep their saved
  values. A rule whose `ENABLED` does not read, ranked above the
  board-wide rule (or with none), makes the board scoped, and the pads
  that reach it keep their saved values (before, it was dropped as
  disabled). At a priority tie, saved order decides.
- Pad corners and shape codes (#54): a pad's bottom corner percent is
  read; a surface pad on the bottom takes it (before, the top one, often
  0), and a library footprint with such a pad is written instead of
  refused. A drilled board pad whose two corners differ is reported; a
  library footprint with a through-hole pad whose two corners differ is
  refused, also where no per-layer shape says so. A face whose main
  shape code is 9 takes its own percent, also where its per-layer shape
  is not 9 (before, 0). Shape code 4 reads as a rounded rectangle when
  it has a percent; code 5 (an arc) is reported with the shape the pad
  keeps (`pcb.pad_shape_arc`, `footprint.pad_shape_arc`, new).
- Free pad regions (#48): a copper region in no component whose
  `PADINDEX` names a pad by record now becomes that pad's custom outline
  (before, it was board copper and the pad kept its placeholder shape);
  one that cannot shape its pad stays copper and is reported. A region in
  a placed footprint takes the pad its record names before searching by
  place.
- Mask from the hole (#47): a manual pad whose solder mask is measured
  from its hole edge now opens the disk the source opens where its hole
  and copper are round (its own value set to grow it there; before, the
  opening was its copper grown by its expansion); other such pads, and a
  bottom face the one value cannot hold, are reported
  (`pcb.pad_mask_from_hole`, `pcb.pad_mask_from_hole_lost` and their
  `footprint.` forms, new).
- Unread per-layer blocks (#39): a board pad whose per-layer size and
  shape block does not read whole is now reported on every board, with
  the kinds of data the block holds that the pad cannot carry
  (`pcb.pad_layer_block_unread`, new). Before, it was reported only on a
  board with inner copper, as inner sizes lost. A library footprint with
  such a pad was already refused, naming the pad.
- Board pad sizes by layer (#37): a drilled pad whose bottom or inner
  copper differs from its top keeps those sizes as its `layer_sizes`
  (top, middle and bottom). Before, every layer took the top size without
  a word, and a drilled pad's mask was judged on its top size on both
  faces. Inner sizes that differ by layer, sizes the file cannot store,
  and bottom or inner shapes other than the top one are reported
  (`pcb.pad_layer_size_dropped`, new). The sample
  board `simple.PcbDoc` has surface pads only, so its output and summary
  do not change.
- Board pad tenting (#41): a pad face tented by its own flag bits (mask
  mode 2) or, for a pad that follows the rule, by the board-wide solder
  mask rule's tenting opens no solder mask: a tented surface pad lists no
  mask layer. Before, tenting was dropped and every pad kept its
  opening. A tented face the pad model cannot close (a drilled pad's, or
  a surface pad's whose paste opening is removed) keeps its opening and
  is reported (`pcb.pad_tenting_lost`, new). `pcb.mask_rule_tenting` now
  says pads take the rule's tenting, and is written only when a face
  really tents (a bottom-only `ISTENTINGBOTTOM` under the copy rule no
  longer counts). Where narrower mask rules apply or the rules do not
  read, following pads keep their own bits (`pcb.rule_tenting_unused`,
  new); a tenting field that does not read is reported
  (`pcb.mask_rule_tenting_unread`, new). An untented pad converts as
  before.
- Drawn pad openings (#45): a paste region linked to the pad under it
  (`PADINDEX`, its record from 1 as for copper regions) now replaces the
  pad's paste opening instead of adding to it: such a pad lists no paste
  layer on that face. Before,
  the region was drawn and the pad's computed paste opened too. A custom
  mask shape with no region drawn now removes that opening, and one with
  a linked solder region makes the region the mask opening. A paste or
  mask region naming a pad the board does not have is no longer drawn.
  Paste openings on linked pads change. New codes:
  `pcb.opening_region_link_mismatch`, `pcb.opening_region_no_pad`,
  `pcb.pad_paste_drawn`, `pcb.pad_mask_drawn`, `pcb.pad_mask_drawn_open`,
  `pcb.pad_mask_drawn_unread`, `pcb.pad_mask_shape_no_region`,
  `pcb.pad_mask_shape_open`, `pcb.mask_shapes_unread`.
- Separate bottom mask expansion (#44): a manual pad's separate bottom
  solder mask value is read. A surface pad on the bottom takes it as its
  own value (before, the top value). A drilled pad keeps the top value,
  and what its bottom value would have done is reported
  (`pcb.pad_mask_bottom_lost`, `pcb.pad_mask_bottom_unheld`, new); a
  library footprint pad is treated the same way
  (`footprint.pad_mask_bottom_lost`, `footprint.pad_mask_bottom_unheld`,
  new; a surface pad on the bottom takes the bottom value as its margin),
  and a board-wide solder mask
  rule's separate bottom value (`pcb.mask_rule_bottom_unheld`, new). Pads
  without the flag convert as before.
- Board paste rules (#43): a board-wide paste rule that gives no paste
  (`USEPASTE` false, an expansion at or below -1000 mm, or a percent of
  -100 or less) now takes the paste of the surface pads that follow it,
  and the board's paste value is then no expansion (before, a -99999 mil
  rule became the board's value, -2539.97 mm); one with a percent sizes
  each pad's opening by area, as the pad's own length. Before, both were
  dropped and the rule's expansion alone was read. New codes:
  `pcb.paste_rule_unused`, `pcb.paste_rule_field_unread`,
  `pcb.paste_percent_not_carried`, `pcb.paste_percent_unsized`,
  `pcb.paste_rule_cache_differs`. The sample board's paste rule has none
  of these fields, so its output does not change.
- Octagonal pads (#42): every octagon is cut by one rule, each corner's
  two legs a quarter of the shorter side (`min(w, h) / 4`), in library
  footprints, on boards and in the region-cover tests alike. Library
  footprints were cut by the regular-octagon share,
  `(1 - 1/sqrt(2))` of the shorter side (about 0.293), so their octagon
  pads' corners are now about 0.043 of the shorter side shallower on each
  leg. A board octagon was a rectangle; it is now a custom outline
  (`pcb.pad_octagon_custom`, new), with a kept opening its expansion
  would grow or shrink (`pcb.pad_octagon_opening`, new) and a drilled
  octagon's per-layer sizes (`pcb.pad_octagon_layer_shape`, new)
  reported. One whose size gives no outline the board can hold stays a
  rectangle (`pcb.pad_octagon_rect`, now said only then). As a custom
  pad, a board octagon is no longer resized by Signex's design rule check
  auto-fix, which leaves custom pads alone. No sample file has an
  octagonal pad, so no sample output changes.
- The vendored Signex crates moved from signex trunk 68c548bef to
  4958518b5. The conversion sets the crates' other new fields to their
  defaults (pour corners and hatching, end caps, locks, drill slots, pad
  thermals, footprint cutouts, pin inside marks, note format, symbol
  fill).

## Database libraries

`signex-altium-import library Parts.DbLib --output <dir>` converts a database
library: its rows become parts, and the schematic and footprint libraries the
rows name supply their symbols and footprints. A `.DbLib` is given on its own.

- **Tables.** Each enabled table becomes one library table named after it; a
  disabled table is reported (`table.disabled`, info). A table the database
  does not hold is reported (`table.missing`, error). A table that names one
  column twice has its rows skipped (`table.column_repeated`, error).
- **Key.** The column whose field map has `FieldType=0` is the part number.
  A repeated key gets `~2`, `~3` (`part.pn_collision`). A row without a key
  value is skipped (`row.key_missing`); a table with no key field has all its
  rows skipped (`table.no_key`).
- **Columns.** Each column becomes, in this order of precedence: what the
  `--map` file says; else the database library's own field map (the key, a
  reserved name, or a parameter name); else a parameter named like the column.
  The same recognition as for symbol parameters then applies by name:
  `Manufacturer`/`Manufacturer Part Number` (numbered variants are
  alternates), `Supplier n`/`Supplier Part Number n`/`Supplier Order Qty n`,
  `Datasheet`, `HelpURL`, `ComponentLinkNURL`, and the class template's
  slots (a measurement only when the value parses with a unit).
- **Reserved names.** `[Library Ref]` and `[Library Path]` name the symbol,
  `[Footprint Ref]`/`[Footprint Path]` the footprint, `[Footprint Ref n]`/
  `[Footprint Path n]` (n = 2, 3, ...) the alternate footprints in order,
  `[Description]` the description. Simulation fields (`[Sim ...]`) are
  reported once per table (`table.sim_skipped`, info) and not imported.
- **Paths.** A library path is looked up as given, then relative to the
  `.DbLib`, then by file name (without case; `\` and `/` both separate) in the
  `--search-path` folders and the `.DbLib`'s own search path (relative to it,
  with sub-folders when it says so). Paths from another machine therefore
  resolve by their file name. Each library is read once, however many rows
  name it, and only the symbols and footprints rows name are written.
- **Skipped rows.** A row whose symbol, or any footprint it names, cannot be
  found is skipped and reported as an `error` (`row.symbol_missing`,
  `row.symbol_library_missing`, `row.footprint_missing`,
  `row.footprint_library_missing`), so the run exits 2. A row that names no
  footprint gets a part without one. Parts are `released`.
- **The database.** `--db` overrides the stored one: a folder of per-table
  `<table>.csv` files, an Access file, or a connection string naming one.
  Otherwise the stored path is looked up like a library path. On Linux an
  Access file (`.mdb`, `.accdb`) is read by running `mdb-tables` and
  `mdb-export` (mdbtools, GPL) as separate processes; they are never linked
  or bundled, and a missing mdbtools gives an error with the install hint.
  The export is tab-separated: `mdb-export` does not quote its header, so a
  column name holding a comma would split in a comma-separated one and every
  later column would carry the next one's name. An exported row whose cell
  count differs from the header's is refused, and so is a table that names
  one column twice (`table.column_repeated`, error).
  Direct connections through the Access driver (Windows) are not
  implemented: use `--db <folder>` there. Other database kinds: export the
  tables to CSV.
- **The mapping file.** `--map map.toml` has one table per database table
  (`[tables."Resistors"]`), with `"<column>" = "<target>"` entries; a target
  is `[Key]`, `[Skip]`, a reserved name, or a parameter name (a column named
  `Maker` mapped to `Manufacturer` is read as the manufacturer). The mapping
  every table actually used is written as `import-mapping.toml` beside the
  report in the same format; passing it back reproduces the run.

## Report codes

Every approximation or loss has a stable code, `<area>.<what>`; a code never
changes meaning. The single-file `--json` summary groups items by message and
lists all of them; the library report (`import-report.json`) keeps each item
with its code, severity and source. Severities are the library converter
contract's: `info` (nothing lost), `approximated` (written, approximately),
`dropped` (written, part left out), `error` (item not written).

One item can stand for several source items (#91): its detail `items` is
how many (a footprint's pads, say), and the summary's `count` for a
message adds each item's `items`, 1 for an item without it. A pad line a
part repeats once per pad is written once per library footprint, or once
per placed footprint on a board, for these families:
`footprint.pad_paste_removed` and `pcb.pad_paste_removed` (a pad's own
expansion; one saved from the board's rules, or the board's paste rule,
stays one item per pad). The message names the footprint,
up to eight pads and the distinct values; the detail lists `pads`, the
distinct `values_mm` and `footprint`. On a board every pad line of these
families, merged or not (and `pcb.pad_mask_removed`), names the placed
footprint in its detail `footprint`, except the line for the board's paste
rule; a free pad names none.

| Code | Severity | Meaning |
|---|---|---|
| `symbol.pin_ieee_unmapped` | dropped | A pin's IEEE symbol code with no Signex shape (detail `ieee_code` and `slot`: `inside`, `outside`, `inner_edge`, `outer_edge`) |
| `symbol.bezier_polygon` | approximated | A library symbol bezier that is not a run of cubic curves (4, 7, 10, ... points) imported as its control polygon |
| `symbol.rounded_rect_radius` | approximated | A library symbol rounded rectangle with different x and y corner radii takes the smaller |
| `symbol.display_mode_dropped` | dropped | A pin or graphic of a display mode beyond the two Signex bodies |
| `symbol.pin_decoration_merged` | approximated | A pin with an inner and an outer edge symbol keeps both; placement shows the outer |
| `symbol.text_sanitized` | approximated | Control characters or a triple apostrophe in a pin text replaced |
| `symbol.text_placement_not_carried` | approximated | Once per library with visible symbol texts turned or justified other than left-bottom (#178): Signex draws them unturned from their location (detail `texts`, `turned`, `justified`; a text may be both) |
| `symbol.reference_unresolved` | approximated | A parameter reference in a library symbol names none of its parameters; its text is kept (detail `reference`, `owner`) |
| `symbol.pin_numbers_split` | approximated | A library pin listing several pads written as one stacked pin per pad, the first drawn (detail `pin`, `pads`) |
| `symbol.pin_number_duplicate` | approximated | A pad of a split library pin is also another pin's number in its unit and mode (detail `pin`, `number`) |
| `symbol.comment_value_unset` | info | Library symbols whose `Comment` refers to `Value` and which have no Value, the source's "no value yet"; each keeps the default comment. One line per library naming them, in a single-library import and in a library-contract run alike (#100; detail `owners`, `owner` for one, `items`; in a library-contract run each symbol's `sources` and `ids` too) |
| `footprint.text_sanitized` | approximated | Control characters or a triple apostrophe in a pad number replaced |
| `part.pin_map_unread` | error | A footprint model has a pin map this reader cannot decode; part skipped |
| `sch.rounded_rect_square` | approximated | Sheet rounded rectangle imported with square corners |
| `sch.bezier_polygon` | approximated | Sheet bezier imported as its control polygon |
| `sch.image_border_style` | approximated | A bordered image whose border sets a width (`LineWidth` above 0) or a colour (`Color` not black): the border is placed as Signex's line, without them (#108; detail `file`, `width`, `color`) |
| `sch.image_dropped` | dropped | An embedded image not imported: no stored bytes, bytes that do not inflate or read, a picture Signex does not place, or a caller that writes no image files; for a sheet image, a part's or a library symbol's (#92, #108; detail `file`, and `part` or `symbol`) |
| `sch.image_linked` | dropped | A linked image not imported: the file it names is not read (#92; detail `file`) |
| `sch.image_preview` | approximated | An image placed from its stored preview, at the preview's size: a metafile, or native bytes that do not read (#92; detail `file`) |
| `sch.image_rotation_dropped` | approximated | A turned sheet image placed unturned: a Signex image does not turn; or a part's or library symbol's picture with a turn of its own, which turns with the part only (#92, #108; detail `file`, `orientation`, `rotation`, and `part` or `symbol`) |
| `sch.record_dropped` | dropped | Other schematic record type not imported (detail `record`); also a parameter (41) whose owner keeps none, "parameter of a record of type N" (#78; detail `record`, `owner_record`) |
| `sch.note_not_carried` | approximated | A note imported as a framed text note without what it still loses: its folded corner and shadow, its collapsed state when collapsed, its word-wrap switch when off (#78, #109; detail `collapsed`, `word_wrap`, `clip`, `lost`) |
| `sch.note_tabs` | approximated | A note's text has tabs, each imported as a space: tab stops are not kept (#78) |
| `sch.directive_look_not_carried` | approximated | One look of a parameter set's flag that the source sets away from its default and Signex has no home for: direction (only a pair's glyph or a set folded into a blanket, #149), tiny style, colour (only a set folded into a blanket, or a merged pair's other half, #147) or label, one line per look (#102; detail `look`, `value`, `position`, `became`: `net_parameters`, `diff_pair` or `blanket_class`). Was `sch.directive_not_carried`, one line per set |
| `sch.directive_rule_dropped` | dropped | A `Rule` parameter of a parameter set not imported (#78; detail `name`, `text`) |
| `sch.directive_child_dropped` | dropped | A `CompClassName` parameter, or one no directive reads, of a parameter set not imported (#78; detail `name`, `text`) |
| `sch.directive_text_dropped` | dropped | A visible parameter of a parameter set whose text is not drawn (#78; detail `name`, `text`) |
| `sch.diff_pair_merged` | approximated | The pair set on the other half of a pair merged into the pair's one directive (#78; detail `kept`, `merged`: positions in mm) |
| `sch.diff_pair_class_mismatch` | approximated | The two sets of a pair name different pair classes; the positive half's is kept (#78; detail `kept`, `dropped`) |
| `sch.diff_pair_unmerged` | approximated | A pair set whose net's name does not match it with the other half's set, kept as a directive of its own: Signex may list the pair twice (#78; detail `position` in mm) |
| `sch.blanket_bounding_box` | approximated | A blanket outline that is not a rectangle imported as its bounding box (#78; detail `vertices`) |
| `sch.blanket_style_not_carried` | approximated | A blanket imported without its outline colour, fill, line style or collapsed state (#78; detail `color` and `fill` as `#RRGGBB`, `line_style`, `collapsed`) |
| `sch.blanket_no_outline` | dropped | A blanket with no outline vertices not imported (#78) |
| `sch.blanket_class_inferred` | approximated | A blanket's net class taken from a parameter set on its outline, inferred from where the set stands, on no wire (#78; detail `class`, `position` and `blanket` corners in mm) |
| `sch.junction_added` | info | A junction added where a wire end, bend point, pin end or power port lies on the middle of a wire, which the source joins there (detail `x`, `y` in mm, `objects`, `wires`: the directions through the point, `crossing`: two or more, so all are one net) |
| `sch.reference_unresolved` | approximated | A parameter reference names no parameter; its text is kept (detail `reference`, `owner`) |
| `sch.port_end_unmatched` | approximated | A port touches nothing, but an end is within 10 mil of a wire end, pin end or harness point (detail `port`, `distance_mil`: the nearest, `x`, `y` in mm) |
| `sch.pin_numbers_split` | approximated | A placed part's pin listing several pads written as one stacked pin per pad, the first drawn (detail `designator`, `pin`, `pads`) |
| `sch.overline_names_joined` | approximated | Two source names written as one overlined name on a sheet, so Signex joins nets the source keeps apart: net names together, and the entries of one harness together (detail `written`, `names`, and `harness` for entries); in a project also across sheets, for power ports, off-sheet connectors and global ports (#65; detail `written`, `names`, `sheets`: each name's sheets) |
| `sch.overline_kept` | approximated | An overlined name kept with its backslashes: without them only spaces are left (detail `text`) |
| `sch.pin_number_duplicate` | approximated | A pad of a split pin is also another pin's number in its unit and mode (detail `pin`, `number`) |
| `sch.comment_value_unset` | info | Placed parts whose `Comment` refers to `Value` and which have no Value of their own, the source's "no value yet"; the Comment counts as blank. One line per sheet naming them, the units of one part once (#100; detail `owners`, `owner` for one, `items` counting the units) |
| `sch.value_from_comment` | approximated | A part's visible `Comment` differs from its hidden `Value` and became the value (detail `owner`, `value`, `hidden`) |
| `sch.unit_value_replaced` | approximated | A unit's own `Value` differs from the one all units of its part get (detail `owner`, `value`, `hidden`), or its `Comment` does, visible or the only value it has (detail `owner`, `value`, `comment`) |
| `sch.parameter_not_drawn` | approximated | A parameter visible on the source sheet is not drawn: its reference resolves to nothing, the part keeps no field of that name, Signex shows other words for that name, the field of that name holds other words, or a text of that name is drawn already; the message says which (detail `owner`, `parameter`) |
| `sch.parameter_mirror_not_carried` | approximated | A visible parameter marked mirrored is drawn unmirrored (#105; detail `owner`, `parameter`) |
| `sch.text_style_not_carried` | approximated | A text's font style Signex cannot hold: the family on a symbol body's text frame (once per library body), bold and italic on a `.SchLib` symbol's text or text frame, underline, a font rotation not folded into the text's orientation (#106, #129, #135, #174; detail `kind`, `text`, `font`, `lost`) |
| `sch.default_font_assumed` | info | The sheet names no default font (`SystemFont` missing, or naming no font of the table): font 1 is taken as the default when families are compared, or, with no font 1, no family is carried; once per sheet (#106; detail `system_font`, `font`) |
| `sch.additional_unreadable` | dropped | The stream that holds the sheet's harnesses is damaged; no harness imported |
| `sch.harness_type_missing` | approximated | A harness object without a type imported as `HARNESS` |
| `sch.harness_connector_split` | approximated | A connector with unevenly spaced entries imported as several on one harness (detail `harness`, `connectors`) |
| `sch.harness_port_type_dropped` | dropped | A port's harness type is on no connector or sheet entry of its harness (detail `port`, `harness`) |
| `sch.harness_not_carried` | dropped | A harness joins sheet entries, ports or a connector's entry with no connector of its own; Signex does not carry its signals (detail `sheet`, `harness`, `names`) |
| `sch.harness_bus_dropped` | dropped | A bus on a harness connector's entry is drawn but not joined to the entry (detail `harness`, `entry`) |
| `sch.harness_entry_side` | dropped | A connector's entry touches nothing and a wire ends straight across the connector; the entry's side may be read wrongly (detail `harness`, `entry`, `side`) |
| `sch.harness_too_deep` | dropped | On a flat design, harnesses nested more than 64 deep under a port are not followed by the import's checks of the signals' names (detail `port`) |
| `sch.harness_entry_crossing` | dropped | Wires cross at a connector's entry without a junction, and none ends there; the entry is joined to none of them (detail `harness`, `entry`, `wire_ends`: false since a wire that ends there gets a junction, #28, and the place `x`, `y` in mm) |
| `sch.harness_line_over_entry` | dropped | A line of another harness runs over a connector's entry; Signex joins the two, the source does not (detail `harness`, `entry`, `line`: the line's type) |
| `sch.harness_entry_renamed` | approximated | A connector's entry got another name, since Signex would join it to another harness signal (detail `harness`, `entry`, `written`) |
| `footprint.courtyard_text_dropped` | dropped | Text on a courtyard layer not imported |
| `footprint.graphic_layer_unmapped` | dropped | Footprint graphic on a layer Signex does not know (a mechanical layer past 16: "no such layer") or on the board outline or its margin ("a footprint does not draw the board's edge"); mechanical and the other known layers are kept as layer graphics (signex #3133; detail `layer`) |
| `footprint.keepout_line_dropped` | dropped | A keepout track, arc or text off copper in a library footprint (flagged, or on the keep-out layer) not imported: a keepout is a rule, not a drawing (detail `kind`, `layer`) |
| `footprint.region_not_drawn` | info | A named outline region (kind 2) in a footprint, which the source does not draw, not imported; the footprint is written (detail `region`) |
| `footprint.cavity_dropped` | dropped | A cavity region (kind 4) in a footprint not imported: Signex has no place for a cavity; the footprint is written (detail `region`) |
| `footprint.not_written` | error | The footprint is not written; every reason is named (detail `footprint`, `reasons`). Parts that use it are skipped |
| `footprint.region_pad_shape` | approximated | A copper region linked to a pad it covers became the pad's custom outline; the pad's mask and paste openings follow the outline (detail `pad`, `region`) |
| `footprint.region_pad_copper` | approximated | A copper region or fill of one pad number written as a pad of that number, copper and mask, no paste (detail `pad`, `layer`, `region`) |
| `footprint.region_pads_joined` | approximated | Copper joining pads of different numbers that every database row lands on one pin, counted one net; the next item says how it is written (detail `footprint`, `pads`, `pin`, `rows`, `layer`) |
| `footprint.cutout` | info | A board cutout region written as a cutout (detail `region`) |
| `footprint.keepout_flag_unexpected` | approximated | A library region or fill whose keepout flag byte has the keepout bit but is not exactly 2 is read as no keepout (#3; detail `kind`, `flags`); not said on the keep-out layer |
| `footprint.via_dropped` | dropped | Vias that all lie inside pads not imported; the footprint is written (detail `vias`) |
| `footprint.pad_paste_removed` | info | Pads whose own paste expansion takes their paste opening away; one item per footprint (detail `pads`, `values_mm`, `footprint`, `items`). The pad lists no paste layer, so placed it opens no paste, as in the source (#152; a pad with neither opening is refused) |
| `footprint.pad_mask_removed` | approximated | A pad's own mask expansion takes its mask opening away, once per pad with no face, a drilled one included; for a mask measured from the hole (#47), the disk of no size, with the file's value (detail `pad`, `expansion_mm`; `disk_mm`, `from_hole` then) |
| `footprint.courtyard_lines_drawn` | approximated | Courtyard lines or arcs outside the closed courtyard outline (and outside any further closed loop) kept as drawings on their courtyard layer, not part of the courtyard outline; on a board the courtyard box includes them. Counted only when they reach outside the outline's box, an arc as its whole circle, the line width left out (#114, #137; detail `footprint`, `segments`, `outside_mm`: how far the furthest reaches past the outline's box, `search_stopped`: the search for further outlines ran out of its work budget, see `footprint.courtyard_open_bbox`) |
| `footprint.courtyard_second_outline` | approximated | A further closed courtyard loop (not a single circle, which counts in `footprint.courtyard_lines_drawn`), one item each, kept as a drawing on its courtyard layer, not part of the courtyard outline; on a board the courtyard box includes it. Reported only when it reaches outside the outline's box (#114, #137; detail `footprint`, `outline`, `corners`, `outside_mm`) |
| `footprint.courtyard_open_bbox` | approximated | Open courtyard outline, or one of more than 500 lines (tracks, arc chords, and the edges of courtyard regions and fills; the loop search grows with their cube), replaced by its bounding box; never a refusal. All the loop searches of one footprint (the outline's and each further outline's) share a budget of 200 000 000 steps, the same size as the footprint checks', a search counted as its lines cubed; when it is spent no further closed outline is looked for and the lines left are drawings, said by `search_stopped` on `footprint.courtyard_lines_drawn` |
| `footprint.pad_octagon_custom` | approximated | Octagonal library pad written as a custom outline, each corner cut by a quarter of its shorter side (the cut is not read from the file) |
| `footprint.unplated_corners_dropped` | dropped | An unplated hole's copper has corners (a rectangle, an octagon, or a rounded rectangle under 100 %) whose corner point lies outside the hole (round, or a slot with round ends): the pad is written as the hole, and the corners past it are lost. Once per footprint, naming it and the pads (detail `footprint`, `pads`) |
| `footprint.slotted_drill` | info | A footprint has a slotted drill, written exactly: slot length, and its axis as the pad's hole rotation (Y flip negates it). A board places it and its drill file cuts it as written (signex #3128). Only quarter turns: a slot turned otherwise is not written. Once per footprint, naming it (detail `footprint`). Replaces `pad.slot_not_placeable`. |
| `pcb.keepout_line_no_width` | dropped | Keepout line or arc with no width not imported |
| `pcb.keepout_non_copper` | dropped | Keepout on a non-copper layer (not the keep-out layer or the multi-layer) not imported |
| `pcb.footprint_keepout_moved` | approximated | A footprint keepout whose layers are not all board layers becomes a board keepout that does not move with the footprint (#148: every other footprint keepout is the footprint's own) |
| `pcb.footprint_keepout_bits_unknown` | dropped | A footprint's own keepout whose restriction mask has bits above 0x1F: those bits are not kept (#148; detail `restrictions`, `unknown_bits`) |
| `pcb.keepout_bits_unknown` | dropped | A board keepout whose restriction mask has bits above 0x1F: those bits are not kept, the known ones are (#151; detail `restrictions`, `unknown_bits`) |
| `pcb.keepout_restrictions_merged` | approximated | A board keepout or a footprint's own keepout whose restriction mask has no known bit (0, or unknown bits only), whose meaning is not known, becomes a keepout of all copper (#3, #148, #151; detail `restrictions`: the mask as read, `unknown_bits`). Not said for an item on the keep-out layer that is not flagged a keepout. |
| `pcb.keepout_flag_unexpected` | approximated | A track, arc, fill or region whose keepout flag byte has the keepout bit but is not exactly 2 is imported as no keepout (#3; detail `kind`, `flags`); not said on the keep-out layer, where it is a keepout all the same |
| `pcb.keepout_mask_unread` | approximated | A keepout region's restriction property is no 32-bit mask: taken as keeping everything clear (#3; detail `value`) |
| `pcb.source_id_fallback` | info | Footprints with no source id of their own, or a repeated one, take their id from their place in the file; once per board (detail `kind`, `count`). Was `pcb.component_uid_dropped`, once per component |
| `pcb.part_link_by_leaf` | info | Footprints linked to their schematic part by the part's own id alone: the sheet path saved on the board no longer matches (#94; detail `footprints`) |
| `pcb.part_link_by_designator` | info | Footprints linked to their schematic part by their saved designator alone (#94; detail `footprints`) |
| `pcb.part_link_path_broken` | dropped | Footprints whose saved part path names no part on the project's sheets, said even when a later pass links them (#94; detail `footprints`) |
| `pcb.part_link_ambiguous` | dropped | Footprints not linked: their saved path, own id or designator names more than one part, or a part another footprint claims (#94; detail `footprints`) |
| `pcb.part_link_channel` | dropped | Footprints in a repeated channel not linked because Signex cannot tell the channel apart: a repeat form only one side reads, or two repeats of one name placing one sheet (#94; detail `footprints`) |
| `pcb.part_link_missing` | dropped | Footprints not linked: never synced, no part has their keys, or the sheets are too many or too deep to match by own id or designator (#94; detail `footprints`) |
| `sch.source_id_fallback` | info | Symbols or child sheets with no source id of their own, or a repeated one, take their id from their place in the file; once per sheet and kind (detail `kind`, `count`) |
| `pcb.free_pad_kept_in_holder` | approximated | Free pad kept in its own footprint: it has its own mask, paste or thermal value (detail `pad`, `reasons`). A shape the format cannot save is named among the reasons too, but such a board does not save either way |
| `pcb.plane_split_line_dropped` | dropped | Plane split line not imported |
| `pcb.copper_arc_flattened` | approximated | Copper arc that cannot be a board arc imported as straight track segments (#76; detail `reason`: `zero_radius`, `zero_sweep` or `unmapped_layer`) |
| `pcb.plane_void_keepout` | approximated | A plane void (fill or region on an internal plane) or a footprint cutout grown by the plane's pullback could not be a hole in the plane's pour, and is a keepout zone on the plane (detail `layer`, `kind`: `void` or `cutout`; each kind has its own message). The hole goes in the plane's own pour, never in a polygon pour on the plane layer. |
| `pcb.pour_hatch_solid` | approximated | Hatched polygon pour imported as a solid pour |
| `pcb.pour_piece_kept` | approximated | A region, track or arc linked to a pour kept where it was saved: the link names no imported pour, or a pour on another layer (#195; detail `kind`, `reason`: `no_pour` or `other_layer`) |
| `pcb.pour_island_area_unread` | approximated | A pour's `AREATHRESHOLD` is no number: the default 2500 mil² is used (#3; detail `value`) |
| `pcb.pour_neck_width_unread` | approximated | A pour's `NECKWIDTHTHRESHOLD` is no length or below 0: the default 5 mil is used (#110; detail `value`) |
| `pcb.pour_dead_copper_touch` | approximated | Once per board with a pour that removes dead copper: Signex keeps an island touching its net's copper at a single point, where the source needs them to overlap (#110; detail `pours`) |
| `pcb.pour_fill_not_carried` | approximated | Once per board with a pour that carries no stored fill: Signex pours it at open, and its copper may differ from the source's (#193; detail `pours`, and per reason the count of `no_pieces`, `hatched`, `shape_based` and `unread`) |
| `pcb.pour_clearance_scoped` | approximated | Once per board: clearance rules that cover a pour against some objects only are not carried; each pour keeps one clearance to all copper of other nets (detail `rules`) |
| `pcb.pour_edge_scoped` | approximated | Once per board: board outline clearance rules that may cover a pour in a scope not read for pours are not carried for them; each pour takes the next rule that covers it (detail `rules`) |
| `pcb.pour_clearance_by_object` | approximated | A clearance rule whose values against a pour differ by object kind: the pour keeps the widest (detail `rule`, `narrowest_mm`, `widest_mm`) |
| `pcb.pour_connect_scoped` | approximated | Once per board: pour connect rules for some pads or vias only (a `HasFootprint` rule on the pads' side goes to those pads, #200), and per-kind connect rules whose via style is set and is not `Direct` (Signex joins vias directly), are not carried (detail `rules`) |
| `pcb.pad_connect_plane` | approximated | Once per board: pads a pour connect rule for some parts' pads (`HasFootprint`, #200) covers that meet a plane of their net the rule's values would join otherwise than the plane rules; they keep following the pours (detail `pads`: `component`, `pad`, `plane`) |
| `pcb.pour_connect_by_kind` | approximated | A pour has plated through-hole and surface pads of its net inside it that its connect rule joins differently; it joins all of them as the kind with more pads, through-hole on a tie (detail `rule`, `layer`, `kept`, `through_hole_pads`, `surface_pads`) |
| `pcb.pour_relief_spokes` | approximated | A relief connect rule with a spoke count other than 4 or an angle other than 90°: Signex draws 4 spokes along the pad's axes (detail `rule`, `entries`, `angle`) |
| `pcb.pour_rule_unread` | approximated | A pour rule's value or style does not read: the pour keeps the board's clearance or Signex's relief for it (detail `rule`, `field`); for a board outline clearance, `falls_back_to` says what the pour keeps |
| `pcb.edge_clearance_scoped` | dropped | Board outline clearance rules for some objects only, other than pours alone, are not carried for tracks, pads and other copper; one for a net (`InNet`) is kept on that net's pours (detail `rules`) |
| `pcb.edge_clearance_no_project` | dropped | A board imported alone: its board outline clearance rule has no project to hold it, so tracks, pads and other copper lose it; its pours keep theirs (detail `rule`, the rule text) |
| `pcb.clearance_rule_shadowed` | info | A clearance rule below the board-wide one, or below one for the same objects, never applies in the source and is left out (detail `rule`, `by`) |
| `pcb.clearance_default` | info | The board-wide clearance rule equals Signex's default clearance (detail `rule`, `clearance_mm`) |
| `pcb.clearance_rule_redundant` | info | A scoped clearance rule equals the board's clearance and writes no line (detail `rule`) |
| `pcb.clearance_same_net` | dropped | A clearance rule for copper of one net only is not carried (detail `rule`, `netscope`) |
| `pcb.clearance_any_net` | approximated | A clearance rule that also checks copper of one net: Signex checks it between nets only (detail `rule`, `netscope`) |
| `pcb.clearance_adjacent_layer` | approximated | A clearance rule that also checks copper on adjacent layers: Signex checks each layer only (detail `rule`) |
| `pcb.clearance_rule_scoped` | dropped | A clearance rule whose scope the rule text cannot hold is not carried (detail `rule`, `scope1`, `scope2`) |
| `pcb.clearance_rule_unread` | dropped | A clearance rule whose value does not read is not carried (detail `rule`) |
| `pcb.clearance_pairs_unread` | approximated | A clearance rule whose object-pair values do not read keeps its own value for every pair (detail `rule`, `field`) |
| `pcb.clearance_rule_stricter` | approximated | Signex asks more than the source applies: between two nets (detail `rule`, the source's, null for the board setup's own value; `signex_rule`; `source_mm`; `signex_mm`; `nets`, one example, `""` for copper of no net), or for an object-pair value of a net or class rule below the board's same pair (detail `rule`, `pair`, `clearance_mm`, `board_mm`) |
| `pcb.clearance_rule_looser` | approximated | Between two nets Signex asks less than the source applies (detail as for `pcb.clearance_rule_stricter` between nets) |
| `pcb.clearance_reading_skipped` | approximated | The board's nets read the clearance rules in more than 512 ways: where Signex reads them apart from the source is not compared (detail `ways`) |
| `pcb.clearance_class_overlap` | approximated | Nets of a class clearance rule are also in a class listed before it: Signex gives them that class's rules (detail `rule`, `class`, `earlier`, `nets`) |
| `pcb.clearance_rule_too_large` | dropped | A clearance value over 100 mm, more than the rule text holds, is not carried (detail `rule`, `clearance_mm`) |
| `pcb.clearance_rule_disabled` | dropped | A disabled board-wide clearance rule: the board setup has no place for it (detail `rule`, `clearance_mm`) |
| `pcb.clearance_rule_uncertain` | dropped | A clearance rule whose `ENABLED` or `PRIORITY` does not read is not carried (detail `rule`) |
| `pcb.clearance_ignore_pad_to_pad` | approximated | A clearance rule with `IGNOREPADTOPADCLEARANCEINFOOTPRINT=TRUE`, whose meaning is not settled, is carried without it (detail `rule`) |
| `pcb.clearance_by_object` | approximated | A clearance rule's object-pair values the rule text cannot hold: kinds one rule-text object stands for differ (the widest is kept), or a fill, region, text or hole value (detail `rule`, `mixed`, `unheld`) |
| `pcb.clearance_no_project` | dropped | A board imported alone: its scoped clearance rules and net classes have no project to hold them (detail `rule_lines`, `net_classes`) |
| `pcb.rule_shadowed` | info | A width, via, hole size, spacing, height, check or differential pair rule below one for the same objects, or below the board-wide one, never applies (detail `rule`, `rule_kind`, and `by` or `class`) |
| `pcb.rule_default` | info | A board-wide width or via rule whose setup values equal Signex's defaults; its line is still written (detail `rule`, `rule_kind`) |
| `pcb.rule_scoped` | dropped | A rule in a scope Signex does not keep for its kind is not carried: a width, via or hole size rule not for a net, a class the board has, or `All`; a spacing rule not `All` on both sides; a height rule not for the board or one side; a differential pair rule not for a pair class (detail `rule`, `rule_kind`, `scope1`, and `scope2` for spacing, height and pair rules) |
| `pcb.rule_value_unread` | dropped | A width, via, hole size, spacing, height, plane or differential pair value that does not read, or is missing with no known default, is not carried (detail `rule`, `rule_kind`, `field`) |
| `pcb.rule_not_checked` | info | A spacing or height rule whose value is 0 or less, which checks nothing: no line is written; a silk to silk gap of 0 is still written (detail `rule`, `rule_kind`, `field`) |
| `pcb.hole_spacing_stacked` | approximated | A hole to hole rule with `ALLOWSTACKEDMICROVIAS`: Signex has no exemption for stacked microvias (detail `rule`) |
| `pcb.component_clearance_courtyard` | approximated | A component clearance rule is checked between courtyards in Signex, from its horizontal gap; its vertical gap and check mode are not carried (detail `rule`) |
| `pcb.height_rule_min` | dropped | A height rule's smallest or preferred height: Signex checks the largest only (detail `rule`, `fields`) |
| `pcb.height_rule_bodies` | approximated | A height rule is checked in Signex against each part's 3D body from its library; a part with no 3D model is not measured (detail `rule`) |
| `pcb.rule_side_replaced` | approximated | A height rule for one side writes no line (a value of 0 or one that does not read), so Signex applies the board-wide line on that side (detail `rule`, `rule_kind`, `side`, `signex_rule`) |
| `pcb.silk_mask_as_pad` | approximated | A silk to solder mask rule is checked in Signex from silk to pad copper, not to the mask opening; its exposed copper gap is not carried (detail `rule`, `exposed_copper_unheld`) |
| `pcb.check_rule_default` | info | A board-wide short circuit or unrouted net rule Signex checks by default, or a kind with only disabled rules, which leaves Signex's check on: nothing is written (detail `rule`, `rule_kind`, `rule_id`; `disabled` for the second case) |
| `pcb.check_rule_off` | info | A board-wide short circuit rule that allows shorts: the project turns Signex's short check off (detail `rule`, `rule_kind`, `rule_id`) |
| `pcb.check_rule_scoped` | approximated | A short circuit or unrouted net rule for some objects only: Signex checks them as the rest of the board, so shorts it allows are reported (detail `rule`, `rule_kind`, `scope1`, `scope2`, `allowed`) |
| `pcb.check_rule_no_project` | dropped | A board imported alone: the checks its rules turn off and the pair classes its pair rules set have no project (detail `checks_off`, `pair_classes`) |
| `pcb.pair_rule_class` | approximated | A differential pair rule sets its pair class's width and gap, which Signex routes with but does not check; its limits, uncoupled length and impedance profile are not carried (detail `rule`, `class`, `unheld`) |
| `pcb.pair_rule_layers_differ` | dropped | A differential pair rule's preferred width is not one value on every copper layer of the board: the pair class keeps no width (detail `rule`, `field`) |
| `pcb.plane_clearance_from_land` | approximated | A plane clearance rule carried as the plane pour's clearance: Signex keeps it from the other net's copper, not from its hole (detail `rule`). No longer written since #181: another net's via or pad has no land on a plane, so the pour clears from the hole |
| `pcb.plane_rule_scoped` | approximated | A plane connect or plane clearance rule for some objects on a plane only: the plane pour has one setting, from the rule for the whole plane (detail `rule`, `rule_kind`, `scope1`) |
| `pcb.plane_no_connect` | approximated | A plane connect rule that leaves pads and vias unjoined: Signex joins them, with its relief (detail `rule`) |
| `pcb.plane_relief_unheld` | approximated | A plane connect rule's relief entries other than Signex's or its relief expansion: not carried (detail `rule`, `entries`, `expansion_mm`) |
| `pcb.plane_connect_split` | approximated | A plane connect rule that sets pads and vias apart (`PAD.` / `VIA.` fields): the plane pour keeps the rule's own (detail `rule`, `fields`) |
| `pcb.plane_rule_no_plane` | info | Plane connect and plane clearance rules on a board with no internal plane apply to nothing |
| `pcb.rule_min_above_max` | dropped | A rule's minimum above its maximum, which the rule text refuses: neither is carried (detail `rule`, `rule_kind`, `min_mm`, `max_mm`, `layer`) |
| `pcb.rule_preferred_unheld` | dropped | A preferred width or via size Signex has no place for: a net rule's, or a width rule's on one layer (detail `rule`, `rule_kind`) |
| `pcb.rule_impedance` | approximated | A width rule driven by an impedance profile: its written widths are carried, the profile is not (detail `rule`) |
| `pcb.via_rule_max` | dropped | A routing via rule's largest diameter or drill: Signex has no such limit (detail `rule`, `fields`) |
| `pcb.hole_rule_percent` | dropped | A hole size rule in percent of the land: Signex has no such limit (detail `rule`) |
| `pcb.hole_rule_percent_replaced` | approximated | Nets the source checks with a hole size rule in percent: Signex takes that limit from the next absolute rule, or none (detail `limit`, `rule`, `signex_rule`, `net`) |
| `pcb.rule_disabled` | dropped | A disabled board-wide width, via or hole size rule: the board setup has no place for it; or a disabled differential pair, plane connect or plane clearance rule, which Signex has no place for (detail `rule`, `rule_kind`) |
| `pcb.rule_uncertain` | dropped | A width, via, hole size, spacing, height, check, plane or differential pair rule whose `ENABLED` or `PRIORITY` does not read is not carried (detail `rule`, `rule_kind`) |
| `pcb.rule_stricter` | approximated | Signex takes a width, via or hole limit from a rule asking more than the rule the source applies (detail `rule_kind`, `limit`, `rule`, `signex_rule`, `source_mm`, `signex_mm`, `net`, `layer`) |
| `pcb.rule_looser` | approximated | Signex takes a width, via or hole limit from a rule asking less than the rule the source applies (detail as `pcb.rule_stricter`) |
| `pcb.rule_no_project` | dropped | A board imported alone: its width, via, hole size, spacing and height rule lines have no project, and Signex does not check the setup's smallest sizes yet (detail `rule_lines`, `setup_minimums`) |
| `pcb.net_class_repeated` | dropped | A net class whose name repeats an earlier one, case aside, is not written to the project (detail `class`) |
| `pcb.region_too_few_points` | dropped | Region with fewer than 3 points not imported |
| `pcb.footprint_region_split` | info | A footprint copper region whose outline crosses itself or folds back imported as simple polygons, the same copper, each decided on its own (#63; detail `layer`, `pieces`, `corners_dropped`) |
| `pcb.footprint_region_dropped` | dropped | Region inside a placed footprint not imported: a cavity, a region on a plane or the multi-layer, copper whose outline does not come apart into simple loops or curls over its own area (#63), or its kind, outline or pad link is not confirmed (detail `layer`, `reason`) |
| `pcb.footprint_cutout` | info | A board cutout inside a placed footprint written as the footprint's own cutout (detail `footprint`, `layer`) |
| `pcb.footprint_keepout` | info | A keepout inside a placed footprint written as the footprint's own keepout, once per source item (#148; detail `footprint`, `layers`, `restrictions`: the kinds it keeps out) |
| `pcb.footprint_keepout_own_pads` | info | A footprint whose own pads lie inside its own keepout of their kind, once per footprint; written as in the source, and Signex's check flags those pads (#151; detail `footprint`, `pads`: their numbers) |
| `pcb.footprint_pour_cutout_board` | approximated | A polygon cutout inside a placed footprint imported as a board pour cutout that does not move with the footprint (detail `layer`) |
| `pcb.region_not_drawn` | info | A region of a kind the source's outputs never draw (a named outline, a polygon cutout off copper) not imported (detail `kind`, `layer`) |
| `pcb.region_pad_shape` | approximated | A region linked to a pad became the pad's custom outline; the openings it lists (mask, paste, either or neither, as its own expansions decide against the outline) open over the whole outline, and the message says which (detail `pad`, `footprint`) |
| `pcb.region_pad_not_shaped` | dropped | A region linked to a pad not imported: not exactly one surface pad of its component on its layer lies inside it (detail `pads`), the pad already has a custom outline, or the outline cannot be a pad (detail `pad`, `footprint`, `fault`) |
| `pcb.free_region_pad_not_shaped` | approximated | A copper region in no component whose `PADINDEX` names a pad does not shape it, and is imported as board copper as before (detail `reason`, `padindex`; `pad`, `footprint`, and `fault` for an outline that cannot be a pad's, where the pad was found) |
| `pcb.footprint_region_zone` | approximated | A copper region inside a placed footprint imported as board copper that does not move with the footprint, as a footprint copper drawing would take another net (detail `layer`, `reason`) |
| `pcb.footprint_fill_zone` | approximated | A copper fill inside a placed footprint imported as board copper that does not move with the footprint, as a footprint copper drawing would take another net (detail `layer`, `reason`) |
| `pcb.pad_paste_opened` | approximated | A board pad with no paste opening in the source that Signex still opens paste on: it lists no opening, so it takes its type's mask and paste, and its paste value leaves an opening (#152; detail `pad`, `why`, and `footprint` as the other board pad lines name it, left out for a free pad) |
| `pcb.pad_paste_removed` | info | Since #152 info: the pad lists no paste, or its own value closes the paste it takes, so Signex opens none either; where it would, `pcb.pad_paste_opened` says so. A board pad's own paste expansion, or the one it saved from the board's rules (`pcb.rule_cache_used`), takes its paste opening away, or the board's paste rule gives the pads it covers none (#43); the message says which (detail `pad`, `expansion_mm`; `from_rules: true` for a saved value; `from_paste_rule: true`, without `expansion_mm`, for the rule). The pads' own expansions are one item per placed footprint (#91; detail `pads`, `values_mm`, `footprint`, `items`) |
| `pcb.pad_mask_removed` | approximated | A board pad's own mask expansion, or the one it saved from the board's rules (`pcb.rule_cache_used`), takes its mask opening away; on a drilled pad, once per face, judged on the imported pad's copper there (its per-layer size on that face, else its top size); the message says which value (detail `pad`, `expansion_mm`; `face` on a drilled pad; `from_rules: true` for a saved value). A tented face is reported as any other. For a mask measured from the hole (#47), a face whose disk is of no size and the imported pad's copper closes too, with the file's value of that face (`disk_mm`, `from_hole: true`); never a face a custom mask shape owns (#45). Replaces `pcb.pad_hole_mask_kept`; `pcb.pad_no_opening` is no longer written, since such a pad now opens nothing, as in the source. |
| `pcb.pad_mode_unknown` | approximated | A board pad's paste or mask mode byte is above 2, which no file read so far shows; read as following the board's rule. Once per pad and mode (detail `pad`, `mode`: `paste` or `mask`, `byte`) |
| `pcb.pad_mask_from_hole` | approximated | A pad whose solder mask is measured from its hole edge (a disk of the hole plus twice its expansion) cannot hold it: it has no hole, its hole is not round, or its copper is not a circle on both faces; its opening stays grown from its copper (detail `pad`, `why`, and `disk_mm` for the top face of a pad with a hole). Or a held pad's face, whose disk the one value opens to another size (its separate bottom value, or the copper it keeps there being of another size) (detail `pad`, `face`, `disk_mm`, `opened_mm`, `why`) |
| `pcb.pad_mask_from_hole_lost` | dropped | A held pad's face (not tented, not owned by a custom mask shape) whose disk closes where the one value opens it, or opens where it closes it (detail `pad`, `face`, `disk_mm`, `outcome` `opened` or `closed`) |
| `pcb.pad_mask_bottom_unheld` | approximated | A drilled pad on its own mask settings keeps a separate bottom solder mask expansion that differs from its top one, and the source and the board both open its bottom face: the board pad has one value, so its bottom opening is grown by the top one (an octagon's: its bottom value is not carried) (detail `pad`, `top`, `bottom` in mm, `outcome` `grown`) |
| `pcb.pad_mask_bottom_lost` | dropped | A drilled pad's separate bottom solder mask expansion closes its bottom face where the board's one value (its top value) opens it, or opens it where the board closes it (detail `pad`, `top`, `bottom` in mm, `outcome` `opened` or `closed`) |
| `pcb.mask_rule_bottom_unheld` | approximated | The board-wide solder mask rule keeps a separate bottom value that differs from its top one; it is not applied, so the pads that follow the rule and have bottom copper do not take it there. Once (detail `count` of such pads; `why`, `scoped` or `unread`, under narrower rules or rules that do not read, where another rule may cover some of them, so the count is an upper bound and they "may not" take it). Also once per narrower rule that covers pads (#50; detail `count` of the pads with bottom copper it covers, `scoped_rule`) |
| `footprint.pad_mask_from_hole` | approximated | As `pcb.pad_mask_from_hole`, for a library pad: an unheld pad's margin stays its own expansion (same details) |
| `footprint.pad_mask_from_hole_lost` | dropped | As `pcb.pad_mask_from_hole_lost`, for a library pad (same details) |
| `footprint.pad_mask_bottom_unheld` | approximated | A drilled library pad's separate bottom solder mask expansion differs from its top one, and both open its bottom face; the footprint pad has one margin, the top one (detail `pad`, `top`, `bottom` in mm, `outcome` `grown`) |
| `footprint.pad_mask_bottom_lost` | dropped | A drilled library pad's separate bottom solder mask expansion closes its bottom face where the footprint pad's one margin opens it, or the other way round (detail `pad`, `top`, `bottom` in mm, `outcome` `opened` or `closed`) |
| `pcb.opening_region_link_mismatch` | approximated | A drawn paste or solder mask region's `PADINDEX` names a pad that is not under it; it is not linked and stays a drawing. Once per region (detail `layer`, `padindex`) |
| `pcb.opening_region_no_pad` | dropped | A paste or solder mask region's `PADINDEX` names a pad the board does not have: the source draws it nowhere, so it is not imported (detail `layer`, `padindex`) |
| `pcb.pad_paste_drawn` | approximated | A paste region linked to the pad is its paste opening on that face: the pad lists no paste layer there (on a tented surface face, no mask either) (detail `pad`, `face`, `had_paste`, `on_copper`: false for the face a surface pad has no copper on and for every drilled pad) |
| `pcb.pad_mask_drawn` | approximated | A custom mask shape and a solder mask region linked to the pad on that face: the region is its mask opening, so the pad lists no mask layer there (detail `pad`, `face`) |
| `pcb.pad_mask_drawn_open` | dropped | As `pcb.pad_mask_drawn` on one face of a drilled pad whose other face opens: the board pad opens both faces or neither, so it opens this one (detail `pad`, `face`) |
| `pcb.pad_mask_drawn_unread` | approximated | A solder mask region is linked to the pad with no custom mask shape on that face; what it does to the opening is not known, so the opening is left as computed (detail `pad`, `face`) |
| `pcb.pad_mask_shape_no_region` | info | A custom mask shape replaces the pad's opening on a layer with no region linked by `PADINDEX` there: the source opens nothing, and the pad drops that layer and closes it, so Signex opens nothing there either (#153; detail `pad`, `layer`) |
| `pcb.pad_mask_shape_opened` | approximated | A face `pcb.pad_mask_shape_no_region` says the source opens nothing on, that the final pad still opens in Signex by the rule the fabrication images read (#153; detail `pad`, `layer`) |
| `pcb.pad_mask_shape_open` | dropped | As `pcb.pad_mask_shape_no_region` on one face of a drilled pad whose other face opens: the board pad opens this one where the source opens nothing (detail `pad`, `layer`) |
| `pcb.mask_shapes_unread` | approximated | Custom mask shape records that do not read, or name a pad the board does not have; their pads keep their openings. Once (detail `count`) |
| `pcb.pad_tenting_lost` | dropped | A pad face that is tented (covered by solder mask, its own bits or the board-wide rule's, #41) keeps its mask opening, because a Signex pad closes a face only by listing no mask layer beside a paste one: a drilled pad's face (it lists no mask layer, so fabrication opens both), or a surface pad whose paste opening is removed. Once per pad and face (detail `pad`, `face`) |
| `pcb.via_mask_mode_unknown` | approximated | A via's mask mode byte is not 0, 1 or 2, which no file read so far shows; it is read as following the solder mask rules, with no saved expansion. Once per via (detail `via`, counted from 1, `at_mil`, `byte`) |
| `pcb.via_mask_rule_unknown` | approximated | A via follows the solder mask rules, but part of what its rule gives is not known. `undecided`: a rule before the match is skipped, so it keeps its own tent bits and saved expansions. `value_unread`: the covering rule's expansion does not read (its tenting still applies; the saved expansions are kept). `bottom_unread`: the covering rule's separate bottom value does not read (the bottom keeps its saved value). `tenting_unread`: the covering rule's tenting field does not read (the via keeps its own bit there). Once per via and reason (detail `via`, counted from 1, `at_mil`, `why`, `rule`: the covering rule's name, empty for `undecided`). `unread`: the rules stream does not read whole; once for the board, with the `count` of vias that follow the rules (detail `why`, `count`) |
| `pcb.via_mask_from_hole_dropped` | approximated | A via that follows the solder mask rules has its hole-edge flag set; the flag is carried only for a via on its own settings, so its openings grow from its copper. Once per via (detail `via`, counted from 1, `at_mil`) |
| `pcb.via_mask_cache_differs` | info | Vias that follow the solder mask rules saved, on a side, another expansion than the one they take: the value of the rule that covers them, or the 4 mil default where none does (#197). The saved values are only a cache; the rules' value is used. A via on its own settings, one whose rule is not known, one in a mode byte no file shows and a side with no saved value are not compared. Once per board (detail `count`) |
| `pcb.rule_tenting_unused` | approximated | Narrower solder mask rules apply, or the rules do not read, so the board-wide rule's tenting is not given to the pads that follow the rule; each keeps its own tent bits, which may not be its rule's. Once, where tenting can matter: for `unread`, whenever a pad follows the rule; for `scoped`, when an enabled solder mask rule saved tenting on either face, the board-wide rule's tenting would change a following pad, or a following pad has a tent bit set (detail `why`, `count` of following pads) |
| `pcb.paste_rule_unused` | approximated | Narrower paste rules apply, or the rules do not read, so the board-wide paste rule's no-paste or percent sizing is not given to the pads that follow the rule; each keeps its saved or the board's value. Once, where it can matter: with a rules stream that does not read whole, whenever a surface pad follows the rule; otherwise when an enabled paste rule gives no paste or sizes by percent (detail `why`, `count` of following pads) |
| `pcb.paste_rule_field_unread` | approximated | The board-wide paste rule's `USEPASTE` or `PERCENT` is neither empty nor readable; it is read as not set (detail `rule`, `fields`). Also once per narrower paste rule that covers pads (#50; detail `scoped_rule`) |
| `pcb.paste_percent_not_carried` | approximated | A pad of its own outline (a region shaped it) under a percent paste rule: Signex keeps its opening as its outline, so the paste opening stays the copper outline and the whole percent is lost (detail `pad`, `percent`) |
| `pcb.paste_rule_cache_differs` | approximated | Pads that saved a paste value from the rules (mode 1) other than the one a percent or no-paste rule gives them now, beyond one 10 nm step; the rule's is used. Once (detail `count`, `first`) |
| `pcb.paste_percent_unsized` | approximated | A pad whose shape the percent paste rule is not read for (a trapezoid) keeps the board's value (detail `pad`, `percent`) |
| `pcb.mask_rule_tenting_unread` | approximated | A tenting field of the board-wide solder mask rule is neither empty nor true or false; it saves no tenting, so following pads keep their own on that face (detail `rule`, `fields`). Also once per narrower solder mask rule that covers pads (#50; detail `scoped_rule`) |
| `pcb.rule_cache_used` | approximated | The narrower solder mask or paste rule that covers a pad is not known (`pcb.mask_rule_scoped`), or the rules of the kind do not read (`pcb.rules_unread`, `pcb.mask_rule_unread`), so board pads in mode 1 take the value the board's rules gave them at the last save as their own; a saved value equal to the board's leaves the pad on the rule and is not counted. Once per kind (detail `rule`: `solder_mask` or `paste`, `pads`: how many, `why`: `scoped` or `unread`; `unread` when both hold) |
| `pcb.rule_cache_missing` | approximated | Where `pcb.rule_cache_used` applies, board pads that follow the rule with no saved value to take (mode 0, or mode 1 whose saved value is missing or does not read) keep the board's value, which may not be theirs. Once per kind, also when no pad took a saved value; a drilled pad's paste is not counted (detail `rule`: `solder_mask` or `paste`, `pads`: how many, `why`: `scoped` or `unread`) |
| `pcb.rule_cache_differs` | approximated | With its rules read, board pads in mode 1 saved a value from the board's rules that differs from the board's value, or, with narrower rules, from the value of the rule that covers them (#50); that value is used. Once per kind (detail `rule`: `solder_mask` or `paste`, `pads`: how many, `first`: the first five pad names) |
| `pcb.mask_rule_scoped` | dropped | On a board with narrower solder mask or paste rules, pads that follow the rules whose rule's value is not known (a rule tried before the match is skipped, `pcb.rule_scope_skipped`, nothing matches after a skip, or the covering rule's `EXPANSION` does not read); they take their saved values (`pcb.rule_cache_used`), else the board's. Once per kind (detail `rule`: `solder_mask` or `paste`, `pads`) |
| `pcb.mask_rule_narrower` | info | Enabled solder mask or paste expansion rules whose first scope is less than the whole board rank above the board-wide rule (all of them when there is none): each pad takes the one that covers it, other objects the board's value. Once per kind (detail `rule`, `count`) |
| `pcb.rule_scope_chosen` | info | Pads that took, as their own, the expansion of the narrower rule that covers them, or the default where none does, because it differs from the board's value. Once per kind (detail `rule`, `pads`) |
| `pcb.classes_unread` | approximated | The board's classes (`Classes6/Data`) do not read whole: every class fact is unknown, so a rule scoped by a class is skipped where reached (#55; detail `error`) |
| `pcb.class_unnamed` | approximated | Board net, component or pad classes with a blank name are left out (#55; detail `count`) |
| `pcb.rule_scope_skipped` | approximated | A solder mask or paste rule not used for some or all pads, a skip for every pad that reaches it (it may apply, so those pads' rule is not known, `pcb.mask_rule_scoped`): its `ENABLED` or `PRIORITY` does not read (detail `reason`: `field`, `detail`: the field), or its first scope does not parse (`syntax`), is outside the supported subset (`unsupported`), or reaches a fact a pad cannot answer (`unresolved`). Once per rule (detail `rule`, `kind`, `reason`, `detail`) |
| `pcb.mask_rule_none` | approximated | The board has solder mask or paste expansion rules of a kind but no enabled board-wide one; 0 is used. Once per kind (detail `rule`) |
| `pcb.mask_rule_tenting` | dropped | The board-wide solder mask rule tents the objects it covers. Pads that follow the rule take its tenting where it is the rule that covers them (#41; `pcb.rule_tenting_unused` where that is not known, `pcb.pad_tenting_lost` where a pad cannot hold it), and so do vias that follow the rules (#169; `pcb.via_mask_rule_unknown` where that is not known); other objects (tracks) are not tented and keep their openings (detail `rule`) |
| `pcb.mask_rule_unread` | dropped | The board-wide solder mask or paste rule has no value that reads or can be stored; the board's value for it is no expansion, and board pads in mode 1 take their saved values (`pcb.rule_cache_used`) (detail `rule`, `expansion`) |
| `pcb.rules_unread` | dropped | The board's design rules do not read whole: the stream does not read, or ends in a record that does not; the rules not read are not imported, board pads in mode 1 take their saved mask and paste values (`pcb.rule_cache_used`), and the board still converts (detail `error`: the fault's text) |
| `pcb.rule_kind_not_imported` | dropped | The board has design rules of a kind the importer does not read in full (all but the solder mask, paste, matched-length, polygon connect and board outline clearance kinds; a clearance rule is reported, as only pours keep it); once per kind, compared in any case, a rule with no kind as `(none)` (#107; detail `rule_kind`, `count`) |
| `pcb.length_rule_not_carried` | dropped | A matched-length rule that does not become a length group: not enabled or `ENABLED` unreadable, scopes of another form than a pair class or a net class (#163) and `All`, a net class the board lacks or with no net on the board, the board's classes or differential pairs unreadable, a class the board does not have, one naming a pair it lacks or one with no net, a tolerance that does not read or is negative, or fewer than two distinct nets left, once earlier groups' nets are taken out or because its class (per pair, its pair) has fewer than two (#107; detail `rule`, `why`; `rule` is `<rule> <pair>` for a pair) |
| `pcb.length_rule_pair_net_missing` | approximated | A differential pair of a matched-length rule's class whose positive or negative net name is blank or names a net the board does not have: that side is in no group (#107; detail `rule`, `pair`, `side`, `why`) |
| `pcb.length_rule_class_net_missing` | approximated | A matched-length rule over a net class whose class names nets the board does not have: those nets are in no group (#163). Once per rule (detail `rule`, `nets`) |
| `pcb.length_rule_flags` | approximated | A matched-length rule with `CHECK*` flags set `TRUE` that its groups do not express (all but the two pair flags of a rule that gives one group per pair): the groups check the skew over their nets, and what those flags ask for is not modelled; once per rule (#107; detail `rule`, `flags`) |
| `pcb.length_rule_net_shared` | approximated | A net of a matched-length rule that an earlier rule's group holds, left out of this group: a net is in one group only (#107; detail `group`, `net`) |
| `pcb.length_rule_renamed` | info | A matched-length rule whose name an earlier group has: its group takes a number (#107; detail `rule`, `group`) |
| `pcb.board_fill_outline` | dropped | A fill or plain region outside a footprint on a layer Signex draws as lines only (the board outline, its margin) is drawn as an outline (detail `layer`); on any other layer that is not copper it is a filled board drawing (#113) |
| `pcb.overline_names_joined` | approximated | Two board net names written as one overlined name (`N\`, `N\\`), so Signex joins nets the source keeps apart (#30; detail `written`, `names`) |
| `pcb.multilayer_fill_dropped` | dropped | A fill on the multi-layer not imported, rather than written as top copper alone: the board names no signal layer (detail `in_footprint`) |
| `pcb.multilayer_fill_copper` | approximated | Once per board: fills on the multi-layer imported as copper on every signal layer, none on the planes, with no mask or paste opening; the source's plane, mask and paste films and substacks are not checked (#34; detail `fills`, `in_footprint` (of them, a placed footprint's), `layers`) |
| `pcb.multilayer_item_dropped` | dropped | A track, arc, text or polygon pour on the multi-layer not imported, rather than written as top copper alone (#68; detail `kind`, `in_footprint`) |
| `pcb.region_cutout_dropped` | dropped | A free region not imported: a board cutout, a cavity, a polygon cutout on a plane or not read whole, a plain region off copper not read whole, a plain region on the multi-layer, a region flagged a board cutout on another kind than 0 or 1, or a kind not known (detail `layer`, `reason`) |
| `pcb.region_holes_not_cut` | dropped | A free copper or keepout region with holes Signex does not cut: crossing or touching its outline, another hole or themselves they leave copper (or the keepout) there; wholly outside it they cut nothing in Signex; holes that did not read leave it solid (#34; detail `layer`, `kind`, `holes`, `not_cut`, `reasons`: `crosses_outline`, `overlaps`, `self_crosses`, `outside`, `malformed`, `not_finite`, `unread`) |
| `pcb.region_outline_unread` | dropped | A free copper, keepout or plane void region whose outline has a corner that is no number: the corner is left out and the region (or the void it cuts) follows the corners that read; a copper region's openings are not drawn (`outline_not_whole`) (#34; detail `layer`, `kind`: `copper`, `keepout`, `plane_void`) |
| `pcb.region_trailing_bytes` | info | Once per board: region records with bytes after their last hole, of unknown meaning, not read; the holes are kept (#34; detail `regions`, `bytes`) |
| `pcb.plane_void_islands_dropped` | dropped | Holes of a plane void region whose island of plane is not carried, the void whole there (#34, #185). Once per void (detail `layer`, `holes`, `not_carried`, `reasons`: `crosses_outline`, `outside`, `overlaps`, `self_crosses`, `malformed`, `not_finite` for a hole Signex would not cut from the void; `void_kept_out` when the void is a keepout on the plane; `no_plane` when the plane is outside the stack; `unread` when the holes did not read, a line with `layer` and `reasons` only, as the number of holes is not known) |
| `pcb.body_dropped` | dropped | 3D component body not imported |
| `pcb.primitive_dropped` | dropped | Other PCB primitive type not imported (detail `primitive`) |
| `pcb.dimension_dropped` | dropped | A board dimension not imported: a kind Signex does not hold, an unknown or leader kind, a linear one along a slant, one that measures nothing, one with a needed measured point that has no x or y, one on a layer no key names, or one on a layer that is not mechanical, an overlay or the drill drawing (#97; detail `kind`, `record`, and `layer` for the last); also, once each, a dimension storage that does not read (detail `error`) or is cut short (detail `bytes_unread`, `record_limit`) |
| `pcb.dimension_layer_disagrees` | info | A board dimension's layer keys name different layers; the first by the format's drawing order is used (#97; detail `kind`, `record`) |
| `pcb.dimension_look` | approximated | A look of a dimension kind Signex has no setting for, once per kind and look per import (#97; detail `kind`) |
| `pcb.plane_no_outline` | dropped | Plane not written: the board has no outline |
| `pcb.split_plane_nets_lost` | dropped | Split plane written as one pour; other nets' areas lost |
| `pcb.plane_no_net` | approximated | Plane with no net written as a pour without a net |
| `pcb.pullback_not_applied` | approximated | Plane pullback could not be applied; the pour covers the outline |
| `pcb.pullback_corner_beveled` | approximated | Plane pullback beveled at an inner corner of the board outline, where rounding it could not be cut (the cut would split the pour, or the outline is narrower there than twice the pullback): the plane comes a little closer to that corner (detail `layer`, `x`, `y` in mm) |
| `pcb.layer_unmapped` | approximated | Source layer with no Signex layer; its items are on `Unmapped<n>` (detail `layer`) |
| `layer.mechanical_beyond` | approximated | A board's items are on a mechanical layer past 32 with no technical role, which Signex does not hold; they are on `UnmappedMechanical<n>`; once per layer (detail `mechanical`) |
| `footprint.mechanical_beyond` | dropped | A library's footprint graphics are on a mechanical layer past 32 with no technical role, which Signex does not hold; they are dropped; once per layer (detail `mechanical`) |
| `layer.mechanical_pairs_not_carried` | info | The library defines mechanical layer pairs, which a Signex footprint library does not hold (a board does, #84); once per library, a library set's under the library's name and not for a library none of whose footprints is kept (detail `pairs`: the two mechanical numbers of each, `count`, `of`) |
| `layer.mechanical_pair_not_held` | dropped | A board's mechanical layer pair Signex cannot hold, left out: a layer past Mechanical 32, a role layer (assembly, courtyard, outline) paired with a plain mechanical layer or with a role layer that is not its other side, or a pair Signex refuses (#84; detail `pair`: the two mechanical numbers, `why`) |
| `layer.mechanical_pair_unread` | info | A `MECHPAIR<k>` entry with a side missing, a token that names no mechanical layer, a layer paired with itself, a repeat of a pair, or a layer already in another pair (the first pair by k wins); skipped (detail `pair`: k, `of`: the board or library) |
| `layer.id_disagrees` | approximated | Items whose side layer id names another signal, plane or mechanical layer than their layer byte; the byte places them (detail `layer_id`, `layer`: the item's layer by name, `id_layer`: the layer the id names, `count`) |
| `pcb.copper_layer_unheld` | approximated | A board's copper is on Mid 31 and up or Plane 17 and up, which no copper stack the importer reads names; it is on `UnmappedMid<m>` / `UnmappedPlane<m>`, not on another copper layer, and in no fabrication output, DRC or connectivity until the layer is assigned in Signex; once per layer (detail `layer`). Since #86 only for a layer the board's stack does not list |
| `pcb.stack_read` | info | Which row family the board's layer stack was read from and its copper count, or that the header holds no stack rows (detail `family`, `copper`) |
| `pcb.stack_note` | approximated | Something about the stack rows to check: an older family that lists other copper than the one read, a gap in the row indexes, a row with no layer id or one that names no stack layer, a repeated layer id (the first row is kept), a blank deciding key or one whose rows hold no copper, a mask the rows leave out or give no height (Signex's default mask is used), a system row skipped (the board thickness leaves it out), and a stack whose thickness is not used (a gap between copper rows with no dielectric height, or rows whose copper is not the board's), and an embedded stack description that does not decode |
| `pcb.stack_description_order` | info | The embedded stack description names the stack rows in another order; the rows are used, so nothing is lost (#116) |
| `pcb.stack_refused` | approximated | The legacy layer chain loops, or the stack does not run from Top to Bottom (a chain that stops early, rows with no Bottom row: its last layer would take the Bottom layer and the real Bottom copper would merge into it), so no stack is read: a two-layer board is assumed, copper on other layers is on Unmapped layers, and internal planes are not poured |
| `pcb.plane_not_poured` | dropped | An internal plane of a refused stack: no stack holds it, so it is not poured and its copper is missing; once per plane (detail `layer`) |
| `pcb.via_span_provisional` | approximated | Vias with an end on a placeholder byte (31, 54) take the one drill pair that fits, whose span differs from their bytes; once per pair (detail `pair`, `low`, `high`, `count`) |
| `pcb.via_span_ambiguous` | approximated | Vias with an end on a placeholder byte fit two or more drill pairs, so their span is not known; they keep their bytes; once per set of pairs (detail `pairs`, `from`, `to`, `count`) |
| `pcb.pad_opening_drawn` | info | Once per board: pads of placed footprints on a solder mask or paste layer with no hole, carried as filled drawings of their footprint on that layer (detail `pads` drawn with their own outline, `by_region` left to their linked region, `items`) |
| `pcb.pad_opening_shape_unheld` | approximated | Once per board: those pads with a custom mask shape on their own layer; the shape is not carried and the pad's own outline is drawn (detail `pads`, `items`) |
| `pcb.pad_opening_no_area` | dropped | Once per board: those pads whose outline has no area (a zero size); nothing is drawn (detail `pads`, `items`) |
| `pcb.copper_openings` | info | Once per board: solder mask and paste openings over copper regions and fills, drawn as filled drawings, and over copper tracks and arcs, drawn as line and arc drawings (#34) (detail `region_openings`, `fill_openings`, `track_openings`, `arc_openings`, `solder`, `paste`, `items`; one per side drawn) |
| `pcb.copper_opening_approximated` | approximated | Once per board: openings over copper whose expansion or shape is approximated (detail counts `scoped_rule`, `unread_rule`, `paste_percent`, `manual_unread`, `holes_filled`, `holes_unread`, `manual_unconfirmed`, `items`) |
| `pcb.copper_opening_not_carried` | dropped | Once per board: mask records over copper not carried (detail counts `no_primitive`, `pad_link_unread`, `outline_not_whole`, `pour_pieces`, `keepouts`, `other_kinds`, `geometry`, `repeated`, `cut_short`, `items`) |
| `pcb.fill_expansion_bytes_unused` | approximated | Once per board: fills whose bytes 37..42, of unsettled meaning, are not zero; not used (detail `items`) |
| `pcb.removed_rings` | info | Once per board: the via and pad rings removed in the source that are removed in Signex too (detail `vias`, `via_rings`, `pads`, `pad_rings`) |
| `pcb.removed_ring_off_stack` | dropped | Removed rings on a layer the board's copper stack lacks, outside a via's layers, or on a surface or unplated pad, not carried; once per board (detail `rings`) |
| `pcb.removed_ring_outer_pad` | approximated | Pads with a top or bottom ring removed in the source keep it, as a Signex pad keeps its outer rings; their inner rings are carried; once per board (detail `pads`) |
| `pcb.plane_lands_removed` | info | Vias and plated pads through an internal plane of another net (or of no net) have no land on it, as in the source: the plane's token is added to their removed rings (#181); own-net items keep their ring; once per board (detail `vias`, `pads`) |
| `pcb.text_font_stroke` | approximated | Once per board with barcodes: they are drawn with Signex's stroke font, as no Signex text has a barcode (TrueType board strings, designators, comments and footprint free texts keep their face, #145, #203, #214; detail `barcodes`) |
| `pcb.text_font_families` | approximated | Once per board whose free board strings (#145), designators and comments (#203) or footprint free texts (#214) keep a TrueType face in a family the project's fonts do not hold; the message counts each kind there is: the families must be added to the project's fonts folder, else Signex draws those texts in the stroke font (detail `strings`, `footprint_texts` (designators and comments) when any, `free_texts` when any, `families` each once and sorted, `unknown_kinds`: strings of a font kind the format does not define, read as TrueType; `carried`, when any: the board's families a project import copied from its embedded fonts, #168, which are not named to add). No line when every family is carried |
| `pcb.embedded_fonts_no_project` | info | Once per board imported alone that embeds font files (#168): they are not copied, as there is no project to put them in (detail `document`, `fonts` the record count, `families` each once and sorted) |
| `pcb.embedded_fonts` | info | Once per project whose boards embed font files (#168): each one copied into the project's fonts folder and listed in its font list; the line names each family, style and file written (detail `fonts`: `family`, `style`, `file`, `full_name`) |
| `pcb.embedded_font_skipped` | dropped | An embedded font record that gives no font file is not copied, and the import goes on (#168; detail `document`, `record`, `full_name`, `family`, `style`, `why`: `no_family`, `payload_over_cap`, `not_zlib`, `payload_cut_short`, `file_over_cap`, `not_a_font`, `restricted`, `permission_unread`, `project_limit`, or `not_listed` with detail `file` for a file the project font list refused, which is not written) |
| `pcb.embedded_fonts_unread` | dropped | Once per board whose embedded font storage does not read whole (#168): records from the one cut short on are not read; bytes past the header's count are not read (detail `document`, `error`, `cut_at_record`, `past_count_bytes`) |
| `pcb.text_knockout_box` | approximated | Once per board with inverted board strings (#145), designators and comments (#203) or footprint free texts (#214) whose knockout is drawn differently; the message names which: `saved_box` strings whose source box is the saved text box, of them `box_carried` carried as that box (framed, signex #4585) and drawn centred on the ink, which only the measured justifications (centre-middle, centre-bottom) are, and `box_unmeasured_justification` with a usable frame of another justification, drawn as glyphs plus margin, as is the rest; `margin_capped` strings with a margin over 100 mm, drawn with Signex's default margin; the message names only the counts above 0 |
| `pcb.text_truetype_unmeasured` | approximated | Once per board for free TrueType board strings, once for TrueType designators and comments (#203), and once for TrueType footprint free texts (#214; the message names which), that are not measured, or (board strings and footprint free texts only; a designator's or comment's is counted in `pcb.footprint_text_approximated`) are placed by a frame or snap point with a justification the format does not define (#180): the first keep the source's height and position, so they draw larger than in the source and off its baseline (detail `strings`, `families` of the `no_face` strings each once and sorted, `why`: counts of `no_face`, `no_outlines`, `outlines_refused`, `zero_cell`, `unusable_values`, `multi_line` above 0, `unknown_justification`) |
| `pcb.text_bold_drawn_regular` | approximated | Once per board for bold free TrueType board strings, once for bold TrueType designators and comments (#203), and once for bold TrueType footprint free texts (#214; the message names which), drawn from a face that is not bold, because the project has no bold face of their family (#180): Signex draws them regular, where the source emboldens the face (detail `strings`, `families` each once and sorted) |
| `pcb.footprint_text` | info | Once per board with designator or comment texts: carried onto their footprints as `Reference` / `Value` properties (#160; detail `designators`, `comments`, `hidden`, `switch_absent`: texts whose component has no shown switch for them, taken as designator shown, comment hidden) |
| `pcb.footprint_text_approximated` | approximated | Once per board: designator and comment texts drawn otherwise (#160; detail `mirror_differs`, `stroke_differs`, `framed`, `multi_line`, `unknown_justification`); the message names only the counts above 0 |
| `pcb.footprint_text_dropped` | dropped | Once per board: designator or comment texts not carried (#160; detail `extra`: a second one of the same component, `unplaced`: a place or turn the footprint cannot hold) |
| `layer.mechanical_undefined` | info | Items on a mechanical layer past 16 that the header does not define or enable; they keep that layer (detail `mechanical`) |
| `layer.kind_conflict` | approximated | The layer-kind table and a mechanical layer's header kind text name different kinds; the table's is used (detail `mechanical`) |
| `layer.id_unknown` | approximated | Items whose side layer id is in no family the format defines; their layer byte places them (detail `layer_id`, `count`) |
| `pcb.pad_octagon_custom` | approximated | Octagonal board pad written as a custom outline, each corner cut by a quarter of its shorter side (the cut is not read from the file) (detail `pad`) |
| `pcb.pad_octagon_opening` | approximated | An octagonal board pad's solder mask or paste opening is its copper outline: the nonzero expansion that grows or shrinks it, keeping it open, is not carried. Once per pad, opening and face that keeps it; a tented face is reported only as `pcb.pad_tenting_lost` (detail `pad`, `opening`, `face`) |
| `pcb.pad_octagon_layer_shape` | approximated | A drilled octagonal board pad with per-layer sizes keeps them, but its copper is the top size's octagon on every layer (detail `pad`) |
| `pcb.pad_octagon_rect` | approximated | An octagonal board pad whose size gives no outline the board can hold (a side of zero) is imported as a rectangle (detail `pad`) |
| `pcb.pad_layer_block_unread` | dropped | A board pad's per-layer size and shape block does not read whole, on any board (#39); the pad takes its main block's values, and what the block holds is not carried, named in detail `holds`: per-layer shapes and corner radii (a rounded-rectangle corner, a bottom shape) on every pad; on a drilled pad also the hole shape, slot length and hole rotation, and the copper offsets from the hole (detail `pad`, `holds`). On a board with inner copper the inner sizes it holds are `pcb.pad_layer_size_dropped`'s (why `unread`), not named here again |
| `pcb.pad_shape_arc` | dropped | A board pad face with copper whose shape code is an arc (5), a thermal shape a Signex pad does not have; the pad keeps the shape of the face it keeps (a surface pad's own face, a drilled pad's top), a circle or an oval for its size where that face is the arc (detail `pad`, `faces`, `kept`: `circle`, `oval`, `rectangle`, `rounded rectangle` or `octagon`) |
| `footprint.pad_shape_arc` | dropped | As `pcb.pad_shape_arc`, for a library pad (same details) |
| `pcb.pad_layer_size_dropped` | dropped | A drilled board pad's copper size or shape on some layers is not carried: a stack mode other than simple, top-middle-bottom or full (#161; every inner layer takes the mid size, detail `stack_mode` and `differing`: how many of the 29 stored slots differ from the mid size, which may include mid layers the board does not have), full-stack inner layers with no known size (#161; they take the mid size, detail `layers`: a zero slot `zero_slot`, past Mid 30 `past_slots`, a plane the pad has a land on `plane`, #181), a full-stack pad on inner copper with no per-layer block (`no_slots`; every inner layer takes the mid size), a simple pad's stored mid or bottom size other than its top (`simple_sizes_differ`, detail `layers`: `inner`, `bottom` or both; the top size is on every layer), an unplated top-middle-bottom pad with a 0 x 0 mid size (`no_inner_unplated`; it has no inner copper, but Signex removes no ring on an unplated pad, so every inner layer takes the top size), a per-layer block that does not read (every inner layer takes the mid size; what else the block holds is `pcb.pad_layer_block_unread`'s), a middle or bottom size the file cannot store (that layer takes the top size, detail `size_mm`), a top size it cannot store (the pad keeps one size, detail `size_mm`), or bottom or inner copper of another shape or corner than the top (every layer takes the top shape, detail `layers`: `bottom`, `inner` or both). Once per pad and cause (detail `pad`; `layer`: `inner`, `top`, `middle`, `bottom`, or a full-stack pad's inner layer such as `Mid 2`, for a size; `why`: `stack_mode_unknown`, `zero_slot`, `past_slots`, `plane`, `no_slots`, `simple_sizes_differ`, `no_inner_unplated`, `unread`, `not_storable` or `shape_differs`) |
| `pcb.pad_layer_sizes_unproven` | approximated | A top-middle-bottom board pad whose top, middle and bottom sizes differ is carried as stored, but no sample pad of that stack mode has differing sizes (#161). Once per pad (detail `pad`) |
| `pcb.pad_layer_table_unmatched` | approximated | A full-stack drilled board pad's per-layer table does not match the sizes it takes from its main block and slots (#162, "Pad per-layer table"); the slots are used. A row on a layer of the board's stack (Top, Mid 1 to Mid 30, Bottom) whose size, shape or rounded-rectangle corner differs: once per pad and layer (detail `pad`, `layer`: `top`, `bottom` or `Mid n`, `why` `row_differs`, `differs`, `sizes` and `row`: `size_mm`, `shape`, and `corner_pct` where corners are compared). A table that does not read: once per pad (detail `pad`, `why`: `table_short`, `stride_short` or `rows_past_end`) |
| `pcb.pad_no_inner_copper` | info | Drilled plated board pads in the top-middle-bottom stack mode with a 0 x 0 mid size have no inner copper: every inner ring is removed (#161). Once per board (detail `pads`) |
| `project.several_boards` | info | Project has several PCB documents; the first is the project's board |
| `project.harness_definition_merged` | approximated | Several `.Harness` files define a type with different entries; merged (detail `harness`) |
| `project.harness_line_unread` | dropped | A line of a `.Harness` file defines no type (detail `file`, `lines`) |
| `project.harness_file_unreadable` | dropped | A `.Harness` file could not be read (detail `file`, `error`) |
| `part.pn_collision` | approximated | A part number was taken; the part got a `~n` suffix |
| `part.footprint_missing` | error | A named footprint is in none of the given PcbLibs; part skipped |
| `part.footprint_not_written` | error | A named footprint was not written (`footprint.not_written`); part skipped (detail `footprint`) |
| `part.footprint_vias_dropped` | approximated | The part's footprint holds vias inside pads that were not imported (detail `footprint`, `vias`) |
| `part.footprint_no_current` | info | No footprint is marked current; the first is the default |
| `part.model_skipped` | info | A model of another kind, or a footprint bound twice, not imported |
| `part.param_ambiguous` | info | A parameter value kept as text or not imported because it is unclear |
| `part.param_dropped` | dropped | A parameter without a usable name, or one that repeats another |
| `part.text_sanitized` | info | Control characters or a triple apostrophe in a value replaced |
| `part.reference_unresolved` | approximated | A parameter reference in a part field names none of the component's parameters; its text is kept (detail `reference`, `owner`) |
| `part.ansi_pipe_assumed` | info | A record of the part has a value with byte `0x8E` and no UTF-8 form; read as `\|` (an escaped `\|`, not `Ž`), once per record |
| `part.template_incomplete` | info | The class template wants parameters the part lacks |
| `part.row_invalid` | error | The part row failed the writer's checks; part not written |
| `footprint.name_collision` | approximated | A footprint name is already defined; parts bind to the first |
| `model.body_without_model` | info | A body with no 3D model is not imported |
| `model.skipped` | info | A model skipped by `--models skip` |
| `model.extra_body` | error | A footprint holds one model; a further body's model is not imported |
| `model.missing` | error | The body's model is not in the library's model table |
| `model.external` | error | The model is not embedded in the library |
| `model.unreadable` | error | The model's stream is missing or does not inflate |
| `model.not_step` | error | The model is not a STEP file |
| `model.placement_approximated` | approximated | A 2D rotation is added to the z turn, or a bottom-side projection is not applied |
| `library.crossref_mismatch` | info | An integrated library's cross-reference disagrees with its schematic library |
| `library.kept_edited` | info | A file this converter wrote that left the source was edited since; kept |
| `library.kept_refused` | error | `--update`: the file of a footprint refused this run (it did not leave the source) is kept from an earlier run, because it was edited or a part you added uses it; the kept file may be wrong (detail `file`, `kept`) |
| `library.kept_referenced` | info | A file that left the source is kept because a row you added still uses it |
| `table.disabled` | info | A table disabled in the database library is skipped |
| `table.missing` | error | An enabled table is not in the database |
| `table.column_repeated` | error | A table names one column twice (trimmed, case ignored); its rows are skipped, since one column's values would replace the other's |
| `table.no_key` | error | A table has no key field; its rows are skipped |
| `table.sim_skipped` | info | Simulation fields of a table are not imported |
| `row.key_missing` | error | A row has no key value; skipped |
| `row.symbol_missing` | error | A row names no symbol, or the library has no such symbol; skipped |
| `row.symbol_library_missing` | error | A row's symbol library was not found or could not be read; skipped |
| `row.footprint_missing` | error | A footprint a row names is not in its library; skipped |
| `row.footprint_library_missing` | error | A footprint library a row names was not found or could not be read; skipped |
| `table.reserved_unknown` | info | A bracketed target this converter does not know is kept as a parameter of that name |
| `table.lossy_text` | info | A column held bytes that are not UTF-8; they were replaced |
| `library.search_truncated` | info | A search folder holds more files than the listing limit |
| `row.symbol_library_unreadable` | error | A row's symbol library exists but could not be read; skipped |
| `row.footprint_library_unreadable` | error | A row's footprint library exists but could not be read; skipped |
| `symbol.unreadable` | error | A component of a schematic library could not be read; not written |
| `symbol.record_dropped` | dropped | A note, parameter set, blanket or image (#92) in a library symbol, or a parameter of another record there, not imported (#78; detail `record`) |
| `part.symbol_unreadable` | error | The part of a component that could not be read; not written |
| `library.difat_repaired` | info | A library's compound file had stale sector-table entries past the declared count; read with them freed |
| `library.storage_skipped` | info | A footprint library's root storage with data is not in its footprint list (for example its version info); skipped |
| `library.input_unreadable` | error | An input file could not be read (library runs) |

107 codes. The catalogue lives in `crates/signex-altium-convert/src/codes.rs`.
