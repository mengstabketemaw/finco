// Spending habits from the last weeks: typical weeks per category, weekly
// limits that ask a little less than usual, and where money could be kept.
//
// "Day-to-day" is what weekly limits cover: not bills, rent, big one-offs,
// fees, lent money or unknowns (see weeklyCategories).

import type { Plans, Txn } from './api'
import { at, weekStart } from './budget'
import { birr, category, pieces, weeklyCategories } from './money'

const DAY = 86_400_000
const WEEK = 7 * DAY
const TZ = 3 * 3_600_000
/** Weeks of history the habits are worked out from. */
export const LOOKBACK = 8
/** Weeks in a month, to turn a weekly saving into a monthly one. */
const PER_MONTH = 30 / 7

const median = (xs: number[]) => quantile(xs, 0.5)
function quantile(xs: number[], q: number): number {
  if (!xs.length) return 0
  const s = [...xs].sort((a, b) => a - b)
  const i = (s.length - 1) * q
  const lo = Math.floor(i)
  return s[lo] + (s[Math.ceil(i)] - s[lo]) * (i - lo)
}
/** Up to the next 50 birr, so limits are round numbers. */
const round50 = (santim: number) => Math.ceil(santim / 5000) * 5000

/** Category ids weekly limits can cover, without the bills in Plans. */
export function dayToDayIds(plans: Plans): Set<string> {
  const bills = new Set(plans.bills.map((b) => b.category))
  return new Set(weeklyCategories().map((c) => c.id).filter((id) => !bills.has(id)))
}

export interface Week {
  start: number
  /** Day-to-day spending that week. */
  total: number
  by: Map<string, number>
  /** The week still running. */
  current: boolean
}

/** The last `n` whole weeks (since your data starts) and the current one, oldest first. */
export function weeks(txns: Txn[], plans: Plans, n = LOOKBACK, now = Date.now()): Week[] {
  if (!txns.length) return []
  const ids = dayToDayIds(plans)
  const first = weekStart(Math.min(...txns.map(at)))
  const current = weekStart(now)
  const out: Week[] = []
  // Only whole weeks after the first one with data, which may be partial.
  for (let s = Math.max(first + WEEK, current - n * WEEK); s <= current; s += WEEK) {
    out.push({ start: s, total: 0, by: new Map(), current: s === current })
  }
  const index = new Map(out.map((w, i) => [w.start, i]))
  for (const t of txns) {
    if (t.flow !== 'spend' || t.counted === 0) continue
    const w = index.get(weekStart(at(t)))
    if (w === undefined) continue
    for (const part of pieces(t)) {
      if (!part.category || !ids.has(part.category)) continue
      const week = out[w]
      week.total += part.amount
      week.by.set(part.category, (week.by.get(part.category) ?? 0) + part.amount)
    }
  }
  return out
}

export interface Habit {
  id: string
  /** Whole weeks, oldest first. */
  history: number[]
  thisWeek: number
  /** The middle week. */
  typical: number
  /** A cheaper week for you: three in four weeks cost more. */
  low: number
  /** Weekly limit to aim for: about a tenth under typical, never under your cheaper weeks. */
  suggested: number
}

export function habits(all: Week[]): Habit[] {
  const done = all.filter((w) => !w.current)
  const now = all.find((w) => w.current)
  const ids = new Set(all.flatMap((w) => [...w.by.keys()]))
  return [...ids]
    .map((id): Habit => {
      const history = done.map((w) => w.by.get(id) ?? 0)
      const typical = median(history)
      const low = quantile(history, 0.25)
      const suggested = typical > 0 ? round50(Math.max(low, typical * 0.9)) : 0
      return { id, history, thisWeek: now?.by.get(id) ?? 0, typical, low, suggested }
    })
    .filter((h) => h.typical > 0 || h.thisWeek > 0)
    .sort((a, b) => b.typical - a.typical)
}

export interface Idea {
  title: string
  detail: string
  /** About how much a month it could keep, in santim; 0 when it can't be said. */
  monthly: number
}

/** Where money could be kept, biggest first. */
export function squeeze(txns: Txn[], hs: Habit[], now = Date.now()): Idea[] {
  const out: Idea[] = []
  const month = txns.filter((t) => at(t) >= now - 30 * DAY && at(t) <= now)

  // Lots of small snack payments: said below, more usefully than as a category.
  const small = month.filter((t) => t.flow === 'spend' && t.category === 'snacks' && t.counted > 0)

  // Categories where your cheaper weeks are well under your usual ones.
  // Not "Other", and not spiky ones where the cheap weeks are near nothing:
  // there the usual week is a one-off, not a habit.
  for (const h of hs) {
    const monthly = Math.round((h.typical - h.low) * PER_MONTH)
    if (monthly < 20000 || h.id === 'other' || h.low < h.typical * 0.3) continue
    if (h.id === 'snacks' && small.length >= 10) continue
    const c = category(h.id)
    out.push({
      title: `${c.emoji} ${c.label}`,
      detail: `A usual week is ${birr(h.typical, true)}, but one in four weeks you spent ${birr(h.low, true)} or less. Making those the normal keeps about this much.`,
      monthly,
    })
  }

  // Daily internet packages bought again and again.
  const daily = month.filter((t) => t.kind === 'package' && /daily|hrs?\b|hour/i.test(t.description ?? ''))
  if (daily.length >= 8) {
    const total = daily.reduce((s, t) => s + t.amount, 0)
    out.push({
      title: '📶 Daily internet packages',
      detail: `${daily.length} short packages in 30 days, ${birr(total, true)} in all. A weekly or monthly package that costs less than that would pay for itself.`,
      monthly: 0,
    })
  }

  // Paying the same person several times in one day: each transfer has its own fee.
  const sameDay = new Map<string, Txn[]>()
  for (const t of month) {
    if (t.flow !== 'spend' || t.kind !== 'transfer_out' || !t.counterparty) continue
    const k = `${t.counterparty.toLowerCase()}|${new Date(at(t) + TZ).toISOString().slice(0, 10)}`
    sameDay.set(k, [...(sameDay.get(k) ?? []), t])
  }
  const repeats = [...sameDay.values()].filter((g) => g.length > 1)
  const extraFees = repeats.reduce((s, g) => s + g.slice(1).reduce((f, t) => f + t.fee, 0), 0)
  if (repeats.length >= 2 && extraFees >= 5000) {
    out.push({
      title: '🔁 Several transfers to one person in a day',
      detail: `${repeats.length} times in 30 days you sent the same person money more than once on one day. Sending it in one go would have saved the extra fees.`,
      monthly: extraFees,
    })
  }

  if (small.length >= 10) {
    const total = small.reduce((s, t) => s + t.counted, 0)
    out.push({
      title: `${category('snacks').emoji} ${category('snacks').label}, one at a time`,
      detail: `${small.length} payments in 30 days, ${birr(Math.round(total / small.length), true)} each on average. Skipping one in three keeps about this much.`,
      monthly: Math.round(total / 3),
    })
  }

  // All fees.
  const fees = month.reduce((s, t) => s + t.fee + (t.kind === 'fee' ? t.counted : 0), 0)
  if (fees >= 5000) {
    const n = month.filter((t) => t.fee > 0).length
    out.push({
      title: `${category('fees').emoji} Fees`,
      detail: `${birr(fees, true)} in fees over ${n} transfers in 30 days. Fewer, larger transfers cost less in fees.`,
      monthly: 0,
    })
  }
  return out.sort((a, b) => b.monthly - a.monthly)
}

/** Average day-to-day spending per weekday over whole weeks, Monday first. */
export function byWeekday(all: Week[], txns: Txn[], plans: Plans): number[] {
  const done = all.filter((w) => !w.current)
  if (!done.length) return []
  const ids = dayToDayIds(plans)
  const from = done[0].start
  const to = done[done.length - 1].start + WEEK
  const sums = Array(7).fill(0)
  for (const t of txns) {
    const ms = at(t)
    if (t.flow !== 'spend' || t.counted === 0 || ms < from || ms >= to) continue
    const wd = (new Date(ms + TZ).getUTCDay() + 6) % 7
    for (const part of pieces(t)) if (part.category && ids.has(part.category)) sums[wd] += part.amount
  }
  return sums.map((s) => Math.round(s / done.length))
}

export interface SubTag {
  note: string
  amount: number
  count: number
  /** The category it's used with most. */
  category: string | null
}

/**
 * Notes as sub-tags: what was spent under each, biggest first. A split
 * part counts under its own note; the rest of the payment under the
 * payment's note.
 */
export function subTags(txns: Txn[], from: number, to = Infinity, only: string | null = null): SubTag[] {
  const m = new Map<string, SubTag & { cats: Map<string, number> }>()
  for (const t of txns) {
    const ms = at(t)
    if (t.flow !== 'spend' || t.counted === 0 || ms < from || ms >= to) continue
    for (const part of pieces(t)) {
      if (!part.note || (only && part.category !== only)) continue
      const k = part.note.toLowerCase()
      const e = m.get(k) ?? { note: part.note, amount: 0, count: 0, category: null, cats: new Map() }
      e.amount += part.amount
      e.count++
      if (part.category) e.cats.set(part.category, (e.cats.get(part.category) ?? 0) + 1)
      m.set(k, e)
    }
  }
  return [...m.values()]
    .map(({ cats, ...e }) => ({ ...e, category: [...cats].sort((a, b) => b[1] - a[1])[0]?.[0] ?? null }))
    .sort((a, b) => b.amount - a.amount)
}
