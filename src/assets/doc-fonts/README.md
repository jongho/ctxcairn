# Fonts for documents

Word and Hangul documents name fonts that are often not installed. The document view (`src/ui/DocView.tsx`) falls back
to these fonts, through `src/ui/docFonts.css`, when a document's own font is missing.

| Files | Font | Used for | License |
|---|---|---|---|
| `MaruBuri.otf`, `MaruBuri-Bold.otf` | MaruBuri 2.000, Regular and Bold | Hangul in serif (Myeongjo) text | NAVER font license (`MaruBuri-LICENSE.txt`) |
| `Pretendard.otf`, `Pretendard-Bold.otf` | Pretendard 1.309, Regular and Bold | Hangul, Latin, and digits in sans-serif (Gothic) text | SIL OFL 1.1 (`Pretendard-LICENSE.txt`) |
| `Literata.ttf`, `Literata-Italic.ttf` | Literata 3.103, variable | Latin and digits in serif text, italic serif Latin, characters the Hangul fonts lack | SIL OFL 1.1 (`Literata-OFL.txt`) |
| `Inter.ttf`, `Inter-Italic.ttf` | Inter 4.001, variable | Italic sans-serif Latin, characters the Hangul fonts lack | SIL OFL 1.1 (`Inter-OFL.txt`) |

- The Hangul fonts come in Regular (400) and Bold (700), so bold text isn't synthesized. Italic Hangul is slanted by the
  browser; italic Latin uses the real italic fonts.
