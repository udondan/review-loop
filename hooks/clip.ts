// How many columns a character takes: wide ones, such as CJK and emoji, two.
const WIDE = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60\uffe0-\uffe6]|\p{Emoji_Presentation}/u

// How wide characters are in a proportional font, in columns, which are as
// wide as a digit there. Roughly: every font differs, and a cut that is a
// little off only leaves a little room.
const WIDTHS: [RegExp, number][] = [
  [WIDE, 2],
  [/[ijl.,:;'|!` ]/, 0.42],
  [/[Iftr()[\]{}/\\"*-]/, 0.62],
  [/[mwMW@%]/, 1.45],
  [/[A-Z&…—↗]/, 1.15],
]

function proportional(char: string): number {
  return WIDTHS.find(([chars]) => chars.test(char))?.[1] ?? 0.9
}

// How many columns `text` takes: in a terminal every character has its cell or
// two; in the font of an app their width is a guess.
export function width(text: string, app = false): number {
  return [...text].reduce((sum, char) => sum + (app ? proportional(char) : WIDE.test(char) ? 2 : 1), 0)
}

// `text` cut with an ellipsis to fit `columns`; empty when not even a
// character of it fits.
export function clip(text: string, columns: number, app = false): string {
  if (width(text, app) <= columns) return text
  let cut = ''
  let left = columns - width('…', app)
  for (const char of text) {
    left -= width(char, app)
    if (left < 0) break
    cut += char
  }

  return cut === '' ? '' : `${cut.trimEnd()}…`
}
