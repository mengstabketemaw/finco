// What each salary period kept, for the Savings tab: money in minus
// spending, with emergencies shown apart so one
// doesn't hide how the everyday spending went.

import type { Plans, Txn } from './api'
import { budget, inPeriod, emergencies, periods, totals, type Period } from './budget'

const DAY = 86_400_000
const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December']

export interface MonthRow {
  period: Period
  /** Position in `periods()`, as Home uses it. */
  index: number
  /** "November" and 2026: the month most of the period falls in. */
  month: string
  year: number
  income: number
  spent: number
  /** Emergencies, part of `spent`. */
  emergency: number
  /** income − spent. */
  kept: number
  /** What would have been kept without the emergencies. */
  keptWithout: number
  /** Share of the income kept; null with no income. */
  rate: number | null
  target: number
  /** Bills not paid yet (the running period only). */
  unpaidBills: number
  /** Lent here and still owed: in neither `spent` nor `income`, but not in your account. */
  lentOut: number
  byCategory: Map<string, number>
  untagged: number
  running: boolean
  /** Starts before the first salary, so its income is missing: never compared or added up. */
  partial: boolean
}

function monthOf(p: Period, now: number): { month: string; year: number } {
  // A running period is expected to last about 30 days.
  const end = p.end ?? (p.kind === 'cycle' ? Math.max(now, p.start + 30 * DAY) : now)
  const mid = new Date((p.start + end) / 2 + 3 * 3_600_000) // Addis Ababa time
  return { month: MONTHS[mid.getUTCMonth()], year: mid.getUTCFullYear() }
}

/** Newest first. */
export function months(txns: Txn[], plans: Plans, now = Date.now()): MonthRow[] {
  return periods(txns, plans, now).map((period, index) => {
    const list = txns.filter((t) => inPeriod(t, period))
    const tot = totals(list)
    const b = budget(list, period, plans, now)
    const byCategory = new Map(tot.byCategory.map((c) => [c.id, c.amount]))
    const emergency = emergencies(list)
    const kept = tot.income - tot.spent
    const running = period.end === null
    return {
      period,
      index,
      ...monthOf(period, now),
      income: tot.income,
      spent: tot.spent,
      emergency,
      kept,
      keptWithout: kept + emergency,
      rate: tot.income > 0 ? kept / tot.income : null,
      target: b.saveTarget,
      unpaidBills: running ? b.reserved : 0,
      lentOut: list.filter((t) => t.category === 'lent').reduce((s, t) => s + Math.max(0, t.amount - t.repaid), 0),
      byCategory,
      untagged: tot.untagged.amount,
      running,
      partial: period.kind === 'before',
    }
  })
}

/** In minus out, with the running month's unpaid bills already taken off. */
export const net = (r: MonthRow) => r.kept - r.unpaidBills

/**
 * How strongly to colour a month: 4 reached the savings goal, 1 to 3 saved
 * part of it, 0 nothing to compare, −1 to −3 overspent (by a third of the
 * goal, two thirds, more). With no goal, a fifth of the income stands in.
 */
export function level(r: MonthRow): number {
  const n = net(r)
  if (r.partial || n === 0) return 0
  const goal = r.target || r.income / 5 || 1
  const share = Math.abs(n) / goal
  if (n > 0) return share >= 1 ? 4 : share >= 2 / 3 ? 3 : share >= 1 / 3 ? 2 : 1
  return share > 2 / 3 ? -3 : share > 1 / 3 ? -2 : -1
}

/** The biggest payments of a month, by what they really cost you. */
export const biggest = (txns: Txn[], p: Period, n = 5): Txn[] =>
  txns.filter((t) => t.flow === 'spend' && t.counted > 0 && inPeriod(t, p)).sort((a, b) => b.counted - a.counted).slice(0, n)
