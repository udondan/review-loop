import type { Bot, BotList } from '../types'

// No list chooses the bots while a bot is on by itself, and rlp starts a
// new one from the required bots alone: turning off such a bot names the
// other active bots instead, so they stay on.
export function switchArgs(bot: Bot, list: BotList, verb: 'on' | 'off', scope: '--local' | '--global'): string[] {
  const others = list.bots.filter(other => other.bot !== bot.bot && other.active !== 'off').map(other => other.bot)
  if (verb === 'on' || bot.active !== 'auto' || others.length === 0) {
    return [verb, scope, bot.bot]
  }

  return ['on', scope, ...others]
}
