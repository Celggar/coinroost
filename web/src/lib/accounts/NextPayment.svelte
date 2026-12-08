<script lang="ts">
	// A card account's next payment, from its latest statement: when it is due, the minimum and the payment that clears
	// it, and the statement's cut date. A due date already gone by reads as past, so it is never taken for the next one.
	// Short names beside their values: a value never breaks, so a narrow column never parts a name from its amount
	// (evaluation round 2 at 1024 px).
	// Under it, what the bank's purchase alerts made that no statement line has booked yet: how many and their total,
	// and, in warn tone, how many a statement already cut left out. An account with alerts and no statement shows those
	// alone.
	import type { Schemas } from '#lib/api/client.ts';
	import { money, today, wholeDay } from '#lib/format.ts';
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
	// The statement's names, whichever is widest in the language.
	const ROOM = [
		'accounts.due',
		'accounts.was_due',
		'accounts.minimum',
		'accounts.in_full',
		'accounts.cut'
	] as const;
	const purchases = (count: number) =>
		plural(count, 'accounts.purchases_one', 'accounts.purchases_other');
</script>

<dl class="payment" class:past data-payment={statement ? (past ? 'past' : 'next') : undefined}>
	{#if statement}{@render paid(statement)}{/if}
	{#if pending}
		<!-- Names no wider than the statement's own and values as narrow as its amounts: a longer name moved this block's
		     values 7 px off the other cards', and a wider value moved the whole table's columns (evaluation round 1). -->
		<dt class="waiting">
			{t('accounts.pending')}
			{#if !statement}
				<!-- With no statement, its names' room all the same, unseen, inside this name: the values then stand where
				     other cards' do (8 to 12 px to the left, evaluation round 1). A row of its own held them 17 px lower
				     on a phone (round 2). -->
				<span class="room" aria-hidden="true">
					{#each ROOM as key (key)}<span>{t(key)}</span>{/each}
				</span>
			{/if}
		</dt>
		<dd class="waiting">
			{money(-pending.total_minor, currency)}
			<span class="count">{purchases(pending.count)}</span>
		</dd>
		{#if pending.flagged > 0}
			<dt class="waiting left-out">{t('accounts.flagged')}</dt>
			<dd class="waiting"><span class="chip warn">{purchases(pending.flagged)}</span></dd>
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
	/* Its width counts, its height does not. */
	.room {
		display: block;
		height: 0;
		overflow: hidden;
		visibility: hidden;
	}
	.room span {
		display: block;
	}
	/* The count under its amount, quieter, as a value's second line. */
	.count {
		display: block;
		color: var(--muted);
		font-size: var(--text-sm);
	}
	/* A problem in words and tone: the bank's alert said it was charged, and the statement that should hold it does not. */
	.left-out {
		color: var(--warn);
	}
	/* Gone by: it says so in words, and the whole block steps back so the eye does not take it for what is next. What
	   waits for the next statement does not. */
	.past dd:not(.waiting) {
		color: var(--muted);
		font-weight: 400;
	}
</style>
