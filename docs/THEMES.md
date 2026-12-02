# Viscosity themes

Use **Settings → Themes → Import Theme…** to import a theme and make it active. Each theme is a JSON object up to 64 KiB. The custom library holds up to 50 themes. Export saves the active theme as `<id>.viscosity-theme.json` in the workspace. With no workspace open, export copies the JSON to the clipboard.

Start from [Mono Dark](../src/design/themes/mono-dark.json), [Mono Light](../src/design/themes/mono-light.json), [Ink](../src/design/themes/ink.json), [Paper](../src/design/themes/paper.json), [Femboy Pink](../src/design/themes/femboy.json), or [Femboy Night](../src/design/themes/femboy-night.json). Supply every required key below. Palette values are valid CSS colors. Hex colors work across the interface, editor, and terminal. Alpha colors are useful for `overlay` and `shadow`.

## Theme fields

| Key        | Value                                                                                                                                                           |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `schema`   | `viscosity-theme/1`                                                                                                                                             |
| `id`       | A unique ID starting with a letter or digit. Letters, digits, hyphens, and underscores are accepted. `auto`, `mono-light`, `mono-dark`, `ink`, `paper`, `clay`, `clay-dark`, `femboy`, and `femboy-night` are reserved. |
| `name`     | Display name in Settings                                                                                                                                        |
| `type`     | `dark` or `light`, which selects the base editor theme and color scheme                                                                                         |
| `colors`   | Interface palette                                                                                                                                               |
| `syntax`   | Editor token palette                                                                                                                                            |
| `shape`    | Optional corner radii                                                                                                                                           |
| `terminal` | Terminal palette                                                                                                                                                |

## Shape

The optional `shape` object accepts `radius-1` for controls and `radius-2` for panels. Each is optional and takes a CSS pixel length between `0px` and `16px` inclusive. Omitted radii use the interface tokens. Ink and Paper omit shape overrides.

## Interface palette

| Keys                                   | Use                                                                |
| -------------------------------------- | ------------------------------------------------------------------ |
| `bg-0`, `bg-1`, `bg-2`, `bg-3`, `bg-4` | Main canvas, sidebar surface, controls, hover, and selected states |
| `line-1`, `line-2`                     | Hairlines and stronger borders                                     |
| `fg-0`, `fg-1`, `fg-2`, `fg-3`         | Primary, standard, secondary, and muted text                       |
| `accent`, `accent-fg`                  | Accent fill and foreground drawn on that fill                      |
| `focus`                                | Focus ring                                                         |
| `ok`, `warn`, `err`, `info`            | Success, warning, error, and informational states                  |
| `selection`                            | Text selection background                                          |
| `overlay`, `shadow`                    | Dialog backdrop and popover shadow                                 |

## Syntax palette

| Keys                                                 | Use                                                          |
| ---------------------------------------------------- | ------------------------------------------------------------ |
| `comment`, `keyword`, `string`, `number`, `constant` | Comments, language keywords, strings, numbers, and constants |
| `type`, `function`, `variable`, `operator`           | Type symbols, functions, variables, and operators            |
| `tag`, `attribute`, `invalid`                        | Markup tags, attributes, and invalid tokens                  |

## Terminal palette

| Keys                                                                                                                  | Use                                                             |
| --------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------- |
| `background`, `foreground`, `cursor`, `selection`                                                                     | Pane background, default text, cursor, and selection background |
| `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`                                                 | Standard ANSI colors                                            |
| `brightBlack`, `brightRed`, `brightGreen`, `brightYellow`, `brightBlue`, `brightMagenta`, `brightCyan`, `brightWhite` | Bright ANSI colors                                              |

Optional `typography` controls the display and prose font stacks. Each of `display` and `prose` accepts `"sans"` (the UI font stack) or `"serif"` (bundled Source Serif 4 with serif fallbacks). Omitted keys use the UI font stack. New profiles start on Mono Dark (owner brief of 2026-11-30). Automatic appearance follows the system color scheme using Mono Light and Mono Dark; it was the default before, and a profile that was already in use without a chosen theme keeps it (migration 0022 records `auto` for it). Clay, Clay Dark, Ink, Paper, and the Femboy themes remain available in Settings → Themes.

## Monochrome accents

In the Mono themes the accent is pure white (dark) or near-black (light). The interface therefore never uses the accent as a coloured highlight: primary buttons are solid fills (`accent` on `accent-fg`), the active navigation row is a neutral `bg-3` fill, focus rings use `focus` (2px, offset 2px), and links are underlined in `fg-0`. The semantic colours `ok`, `warn`, and `err` are kept for status and diffs only. Your own themes can still use a coloured accent; every component reads the tokens.

## Shape, motion, and surfaces

Popovers, menus, selects, and the agent picker share one surface: `bg-1` (dark) or `bg-0` (light), a 1px `line-2` border, `radius-2`, and the `--vc-elev-soft` plus `--vc-elev-pop-lg` shadows. Ink and Paper keep square corners because components take their radii from `radius-1` and `radius-2`. Motion durations (`--vc-motion-*`) drop to 0ms when Motion is off or the system asks for reduced motion.
