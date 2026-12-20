// How many columns a character takes: wide ones, such as CJK and emoji, two.
const WIDE = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60\uffe0-\uffe6]|\p{Emoji_Presentation}/u

// `text` cut with an ellipsis to fit `columns`; empty when not even a
// character of it fits.
export function clip(text: string, columns: number): string {
  const chars = [...text]
  const width = (char: string) => (WIDE.test(char) ? 2 : 1)
  if (chars.reduce((sum, char) => sum + width(char), 0) <= columns) return text
  let cut = ''
  let left = columns - 1
  for (const char of chars) {
    left -= width(char)
    if (left < 0) break
    cut += char
  }

  return cut === '' ? '' : `${cut.trimEnd()}…`
}
