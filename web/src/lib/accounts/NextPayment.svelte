<script lang="ts">
	// A card account's next payment, from its latest statement: when it is due, the minimum and the payment that clears
	// it, and the statement's cut date. A due date already gone by reads as past, so it is never taken for the next one.
	// Short names beside their values: a value never breaks, so a narrow column never parts a name from its amount
	// (evaluation round 2 at 1024 px).
	// Under it, what the bank's purchase alerts made that no statement line has booked yet: how many and their total,
	// and, in warn tone, how many a statement already cut left out. An account with alerts and no statement shows those
	// alone.
	import type { Schemas } from '#lib/api/client.ts';
	import { LIST, money, today, wholeDay } from '#lib/format.ts';
	import { plural, t } from '#lib/i18n.svelte.ts';

	let {
		statement = null,
		pending = null,
		currency
	}: {
		statement?: Schemas['CardStatement'] | null;
		pending?: Schemas['PendingSummary'] | null;
		currency: string;
	} = $props();

	const due = $derived(statement?.minimum_due_on ?? statement?.cash_due_on ?? null);
	// Today where the person is: in Panama after 7 p.m. the UTC date is already tomorrow.
	const past = $derived(due !== null && due < today());
	// Alerts are purchases: money that left, shown as the amount spent.
	const purchases = (count: number) =>
		plural(count, 'accounts.purchases_one', 'accounts.purchases_other');
</script>

<dl class="payment" class:past data-payment={statement ? (past ? 'past' : 'next') : undefined}>
	{#if statement}{@render paid(statement)}{/if}
	{#if pending}
		<dt class="waiting">{t('accounts.pending')}</dt>
		<!-- The amount and the count may part on a narrow screen, never inside either. -->
		<dd class="waiting">
			<span class="whole">{money(-pending.total_minor, currency)}</span>
			<span class="whole count">{purchases(pending.count)}</span>
		</dd>
		{#if pending.flagged > 0}
			<!-- Under the line it qualifies, as wide as the block: a name as long as this one widened the names' column and
			     ran the values 92 px off a phone's screen. -->
			<dd class="waiting left-out">
				<span class="chip warn"
					>{plural(pending.flagged, 'accounts.flagged', 'accounts.flagged_other')}</span
				>
			</dd>
		{/if}
	{/if}
</dl>

{#snippet paid(statement: Schemas['CardStatement'])}
	{@const amount = (minor: number) => money(minor, statement.currency)}
	{#if due}
		<dt>{t(past ? 'accounts.was_due' : 'accounts.due')}</dt>
		<dd class="due">{wholeDay(due)}</dd>
	{/if}
	{#if statement.minimum_minor != null}
		<dt>{t('accounts.minimum')}</dt>
		<dd>{amount(statement.minimum_minor)}</dd>
	{/if}
	{#if statement.cash_minor != null}
		<dt>{t('accounts.in_full')}</dt>
		<dd>{amount(statement.cash_minor)}</dd>
	{/if}
	<dt>{t('accounts.cut')}</dt>
	<dd>{wholeDay(statement.cut_on)}</dd>
{/snippet}

<style>
	.payment {
		display: grid;
		grid-template-columns: auto auto;
		justify-content: start;
		align-items: baseline;
		column-gap: var(--space-sm);
		row-gap: 2px;
	}
	dt {
		color: var(--muted);
		font-size: var(--text-sm);
		white-space: nowrap;
	}
	dd {
		margin: 0;
		white-space: nowrap;
		font-variant-numeric: tabular-nums;
	}
	.due {
		font-weight: 600;
	}
	/* A gap between the amount and the count on one line, none at a line's start when they part. */
	dd.waiting {
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		column-gap: var(--space-sm);
		white-space: normal;
	}
	.whole {
		white-space: nowrap;
	}
	.count {
		color: var(--muted);
		font-size: var(--text-sm);
	}
	/* A problem in words and tone: the bank's alert said it was charged, and the statement that should hold it does not. */
	.left-out {
		grid-column: 1 / -1;
	}
	/* Gone by: it says so in words, and the whole block steps back so the eye does not take it for what is next. What
	   waits for the next statement does not. */
	.past dd:not(.waiting) {
		color: var(--muted);
		font-weight: 400;
	}
</style>
