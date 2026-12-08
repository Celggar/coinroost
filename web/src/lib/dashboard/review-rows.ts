// The «Por revisar» card's rows that only some households have: what employers owe, and the purchases a statement left
// out. Built here so the card's own file keeps to the rows every household has.
import type { Schemas } from '#lib/api/client.ts';
import { LIST, list, money } from '#lib/format.ts';
import { plural, t } from '#lib/i18n.svelte.ts';
import type { IconName } from '#lib/nav/destinations.ts';

export type Row = {
	key: string;
	open: boolean;
	count: number;
	icon: IconName;
	tone: 'bad' | 'warn' | 'ok';
	title: string;
	detail: string;
	href?: string;
	action?: string;
	primary?: boolean;
};

/** A household with employers gets a row for what they owe; one without, none. */
export function payrollRow(payroll: Schemas['Payroll'] | null): Row | null {
	if (!payroll?.employers.length) return null;
	const owing = payroll.employers.filter((e) => e.owed.length > 0);
	if (!owing.length)
		return {
			key: 'payroll',
			open: false,
			count: 0,
			icon: 'check',
			tone: 'ok',
			title: t('payroll.title'),
			detail: t('review.nobody_owes')
		};
	// Owed money per currency, never summed across them.
	const owedTotals = [...new Set(owing.map((e) => e.currency))].map((currency) =>
		money(
			owing.filter((e) => e.currency === currency).reduce((sum, e) => sum + e.owed_total_minor, 0),
			currency
		)
	);
	return {
		key: 'payroll',
		open: true,
		count: owing.reduce((sum, e) => sum + e.owed.length, 0),
		icon: 'cash',
		tone: 'bad',
		title: t('review.owed', { amount: list(owedTotals) }),
		detail: owing
			.map((e) =>
				t('review.owed_by', {
					name: e.name,
					owed: plural(e.owed.length, 'payroll.owed_one', 'payroll.owed_other')
				})
			)
			.join(LIST),
		href: '#payroll-title',
		action: t('review.see')
	};
}

/** Purchases the bank alerted that a statement already cut left out: something to take up with the bank. No row when
 * there are none, as payroll for a household without employers. */
export function flaggedRow(flagged: { name: string; count: number }[]): Row | null {
	const count = flagged.reduce((sum, a) => sum + a.count, 0);
	if (!count) return null;
	return {
		key: 'flagged',
		open: true,
		count,
		icon: 'bank',
		tone: 'warn',
		title: plural(count, 'review.flagged_one', 'review.flagged_other'),
		detail: flagged
			.map((a) =>
				t('review.flagged_in', {
					name: a.name,
					purchases: plural(a.count, 'accounts.purchases_one', 'accounts.purchases_other')
				})
			)
			.join(LIST),
		href: '/accounts',
		action: t('review.see_accounts')
	};
}
