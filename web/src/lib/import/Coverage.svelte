<script lang="ts">
	// What to download from the bank first: the accounts with a bank file (cash has none to import), the most behind
	// first as the API orders them, from the answer the Cuentas badge counts. A new answer (a confirmed import) replaces
	// the list behind one fade, its room gliding, so the drop zone and the files under it move with it, never in a frame.
	import { untrack } from 'svelte';
	import type { Schemas } from '#lib/api/client.ts';
	import { delayName, tones } from '#lib/coverage.ts';
	import { list } from '#lib/format.ts';
	import { followContent } from '#lib/motion.ts';
	import { plural, t } from '#lib/i18n.svelte.ts';
	import { coverage } from '#lib/nav/counts.svelte.ts';
	import { behindFade } from '#lib/ui/hold-room.ts';

	let { accounts }: { accounts: Schemas['Account'][] } = $props();

	const importable = $derived(new Set(accounts.filter((a) => a.profile).map((a) => a.id)));
	const answer = $derived(coverage.items?.filter((i) => importable.has(i.account_id)) ?? null);
	// The answer as it stood when the block opened, then each new one, behind the fade.
	let shown = $state(untrack(() => answer));
	let box = $state<HTMLElement>();
	const change = behindFade(() => box);
	$effect(() => {
		const next = answer;
		if (JSON.stringify(next) === JSON.stringify(untrack(() => shown))) return;
		untrack(() => change.run(() => (shown = next)));
	});
	const behind = $derived(shown?.filter((i) => i.delay !== 'up_to_date') ?? []);
	const current = $derived(shown?.filter((i) => i.delay === 'up_to_date').map((i) => i.name) ?? []);
</script>

<section class="card coverage" aria-labelledby="coverage-title">
	<div class="head">
		<h2 id="coverage-title">{t('import.coverage_title')}</h2>
		<a href="/coverage">{t('import.coverage_all')}</a>
	</div>
	<!-- The box follows its first child's height, so its room glides when an answer replaces another. -->
	<div class="fit" bind:this={box} use:followContent>
		<div class="answer">
			{#if shown === null}
				<p class="hint">{t('coverage.failed')}</p>
			{:else}
				{#if behind.length}
					<p class="hint">{t('import.coverage_hint')}</p>
					<ul class="rows">
						{#each behind as item (item.account_id)}
							<li class="row">
								<span class="chip {tones[item.delay]}">{delayName(item.delay)}</span>
								<span class="name">{item.name}</span>
								{#if item.days_since !== null && item.days_since !== undefined}
									<span class="days"
										>{plural(
											item.days_since,
											'import.coverage_days_one',
											'import.coverage_days_other'
										)}</span
									>
								{/if}
							</li>
						{/each}
					</ul>
				{/if}
				{#if current.length}
					<!-- The accounts up to date share one line: they need nothing, and as rows they pushed the drop zone out of
					     a phone's first screen. -->
					<p class="row current">
						<span class="chip ok">{delayName('up_to_date')}</span>
						<span class="name">{list(current)}</span>
					</p>
				{/if}
			{/if}
		</div>
	</div>
</section>

<style>
	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		justify-content: space-between;
		gap: var(--space-xs) var(--space-md);
	}
	h2 {
		margin: 0;
	}
	.answer {
		display: grid;
		gap: var(--space-md);
	}
	.answer p {
		margin: 0;
	}
	.rows {
		display: grid;
		gap: var(--space-sm);
		margin: 0;
		padding: 0;
		list-style: none;
	}
	/* The chips stand in one column, so the states read down it; the days keep to the row's end. */
	.row {
		display: grid;
		grid-template-columns: 7.5rem minmax(0, 1fr) auto;
		align-items: baseline;
		gap: var(--space-sm) var(--space-md);
	}
	.row .chip {
		justify-self: start;
	}
	.current .name {
		grid-column: 2 / -1;
	}
	.days {
		color: var(--muted);
		font-size: var(--text-sm);
		white-space: nowrap;
	}
	/* A phone has no room for three columns: the days go under the name. */
	@media (max-width: 560px) {
		.row {
			grid-template-columns: auto minmax(0, 1fr);
			gap: 0 var(--space-sm);
		}
		.days {
			grid-column: 2;
		}
	}
	.fit {
		position: relative;
	}
	/* Clipped only while its height glides: at rest a focus ring past the box shows whole. */
	.fit:global([data-moving]) {
		overflow: clip;
	}
	@media (prefers-reduced-motion: no-preference) {
		.fit {
			transition: height var(--duration-medium) var(--ease-standard);
		}
	}
</style>
