<script lang="ts">
	// What to download from the bank first: the accounts with a bank file (cash has none to import), the most behind
	// first as the API orders them, from the answer the Cuentas badge counts. A new answer (a confirmed import) replaces
	// the card behind one fade, its room gliding, so the drop zone and the files under it move with it, never in a frame.
	import { tick, untrack } from 'svelte';
	import { prefersReducedMotion } from 'svelte/motion';
	import type { Schemas } from '#lib/api/client.ts';
	import { delayName, tones } from '#lib/coverage.ts';
	import { byName, listPieces } from '#lib/format.ts';
	import { plural, t } from '#lib/i18n.svelte.ts';
	import { fadeThrough } from '#lib/motion.ts';
	import { coverage } from '#lib/nav/counts.svelte.ts';
	import { glideRoom } from '#lib/ui/hold-room.ts';

	/** Rows a phone shows: nine long names took the drop zone out of its first screen (round 1, 850 px of 844). */
	const PHONE_ROWS = 5;

	let { accounts }: { accounts: Schemas['Account'][] } = $props();

	const importable = $derived(new Set(accounts.filter((a) => a.profile).map((a) => a.id)));
	const answer = $derived(coverage.items?.filter((i) => importable.has(i.account_id)) ?? null);
	// The answer as it stood when the card opened, then each new one, behind the fade.
	let shown = $state(untrack(() => answer));
	let box = $state<HTMLElement>();
	let changing = Promise.resolve();
	$effect(() => {
		const next = answer;
		if (JSON.stringify(next) === JSON.stringify(untrack(() => shown))) return;
		changing = changing.then(() => replace(next));
	});

	/** What follows the card in the page's column: the drop zone and the files. */
	function followers(node: HTMLElement): HTMLElement[] {
		const out: HTMLElement[] = [];
		for (let next = node.nextElementSibling; next; next = next.nextElementSibling) {
			if (next instanceof HTMLElement) out.push(next);
		}
		return out;
	}

	/** The new answer behind one fade of the whole card, its room gliding to the new height. Where nothing may slide, what
	 * follows fades out with it and comes back at its new place: alone, it went from shown to hidden in one frame and its
	 * card's edge jumped 109 px (round 1). */
	async function replace(next: typeof shown) {
		const fit = box;
		if (!fit) {
			shown = next;
			return;
		}
		const along = prefersReducedMotion.current ? followers(fit) : [];
		await fadeThrough([fit, ...along], async () => {
			const room = fit.offsetHeight;
			fit.style.minHeight = `${room}px`;
			shown = next;
			await tick();
			const content = fit.firstElementChild;
			const height = content instanceof HTMLElement ? content.offsetHeight : room;
			// The glide holds the height while it runs and leaves it to the content after, so the card keeps following its
			// lines when the window changes. A box that followed its content on its own faded what follows in a second time
			// under reduced motion, after this fade, and hid it again for 100 ms (round 2 e2e).
			glideRoom(fit, room, height);
			fit.style.minHeight = '';
		});
	}

	const behind = $derived(shown?.filter((i) => i.delay !== 'up_to_date') ?? []);
	const current = $derived(
		byName(shown?.filter((i) => i.delay === 'up_to_date').map((i) => i.name) ?? [])
	);
</script>

<!-- The card's box: its room glides when an answer replaces another. -->
<div class="fit" bind:this={box}>
	<section class="card coverage" aria-labelledby="coverage-title">
		<div class="head">
			<h2 id="coverage-title">{t('import.coverage_title')}</h2>
			<a href="/coverage">{t('import.coverage_all')}</a>
		</div>
		{#if shown === null}
			<p class="hint">{t('coverage.failed')}</p>
		{:else}
			{#if behind.length}
				<p class="hint">{t('import.coverage_hint')}</p>
			{/if}
			<!-- One grid for the rows and the «Al día» line, so the chips make one column and the names start on one edge. -->
			<div class="table">
				{#if behind.length}
					<ul class="rows">
						{#each behind as item, n (item.account_id)}
							<li class="row" class:extra={n >= PHONE_ROWS}>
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
				{#if behind.length > PHONE_ROWS}
					<p class="more hint">
						{plural(
							behind.length - PHONE_ROWS,
							'import.coverage_more_one',
							'import.coverage_more_other'
						)}
					</p>
				{/if}
				{#if current.length}
					<!-- The accounts up to date share one line: they need nothing. Each name stays on one line, its comma with it. -->
					<p class="row current">
						<span class="chip ok">{delayName('up_to_date')}</span>
						<span class="name"
							>{#each listPieces(current) as piece, n (n)}{#if piece.whole}<span class="whole"
										><span class="label">{piece.value}</span>{piece.mark}</span
									>{:else}{piece.value}{/if}{/each}</span
						>
					</p>
				{/if}
			</div>
		{/if}
	</section>
</div>

<style>
	.coverage {
		gap: var(--space-md);
	}
	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		column-gap: var(--space-md);
	}
	h2 {
		margin: 0;
	}
	/* A link on its own, not inside running text: a finger's 44 px, as the app's buttons (it stood 24 px tall). */
	.head a {
		display: inline-flex;
		align-items: center;
		min-height: 44px;
	}
	p {
		margin: 0;
	}
	.table {
		display: grid;
		grid-template-columns: max-content minmax(0, 1fr) auto;
		column-gap: var(--space-md);
		row-gap: var(--space-sm);
		align-items: baseline;
	}
	.rows {
		display: grid;
		grid-column: 1 / -1;
		grid-template-columns: subgrid;
		row-gap: var(--space-sm);
		margin: 0;
		padding: 0;
		list-style: none;
	}
	.row {
		display: grid;
		grid-column: 1 / -1;
		grid-template-columns: subgrid;
		align-items: baseline;
	}
	.row .chip {
		justify-self: start;
	}
	/* A long name splits into even lines: «pretty» still left «emergencias» alone on a phone's last line. */
	.name {
		text-wrap: balance;
	}
	.current .name {
		grid-column: 2 / -1;
	}
	/* One line each, never split: a name longer than the line ends in «…», its comma kept. A name that wrapped inside its
	   box made one line for the phone's two-line limit however many it took: four lines, no «…», 48 px more (round 3). */
	.whole {
		display: inline-flex;
		max-width: 100%;
	}
	.label {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.days {
		color: var(--muted);
		font-size: var(--text-sm);
		white-space: nowrap;
	}
	.more {
		display: none;
		grid-column: 2 / -1;
	}
	/* A phone has no room for three columns: the days go under the name, and the rows past the first five are a line
	   that counts them, so the drop zone starts in the first screen. */
	@media (max-width: 560px) {
		.table {
			grid-template-columns: max-content minmax(0, 1fr);
		}
		.days {
			grid-column: 2;
		}
		.row.extra {
			display: none;
		}
		.more {
			display: block;
		}
		/* Many accounts up to date make a long line: two lines of it, the whole list one link away on Cobertura. */
		.current .name {
			display: -webkit-box;
			-webkit-box-orient: vertical;
			-webkit-line-clamp: 2;
			line-clamp: 2;
			overflow: hidden;
		}
	}
</style>
