// The import page says what to download from the bank and from when, against a real server (see run.sh): every account
// with a bank file on a line with the date its next statement starts, under its state, the most behind first as the API
// orders them, cash never; a confirmed import moves its account to its new state and date without a reload, and what
// follows moves with it, never in a frame. Its own user, and a clock pinned to 5 Jun 2026: the card's fixture ends on
// 21 Apr (late), the checking account has a movement of 1 Jun entered by hand (up to date, no file), the fixed-term one
// of 1 May (to check, no file), the savings account nothing yet. Each import below empties a state, so on a phone,
// where a state's chip takes a line, what follows has somewhere to move.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { expect, test, type BrowserContext, type Page } from '@playwright/test';
import { expectFadedTop, expectGlidedTop, watchTop } from './frames.ts';
import { say } from './messages.ts';
import { totp } from './totp.ts';

const fixture = (name: string) =>
	readFileSync(fileURLToPath(new URL(`../../spec/fixtures/${name}`, import.meta.url)));
const statement = {
	name: 'input.csv',
	mimeType: 'text/csv',
	buffer: fixture('bac-account/input.csv')
};
const lines: number = JSON.parse(fixture('bac-account/expected.json').toString()).result
	.transactions.length;
const TODAY = '2026-06-05';

test.describe.configure({ mode: 'serial' });
test.use({ locale: 'es-PA' });
let session: Awaited<ReturnType<BrowserContext['storageState']>>;

test.beforeAll(async ({ browser }) => {
	const secret = process.env.E2E_COVERAGE_SECRET ?? '';
	expect(secret, 'run through e2e/run.sh').not.toBe('');
	const page = await browser.newPage({ locale: 'es-PA' });
	await page.goto('/accounts');
	await page.getByLabel(say('login.email')).fill(process.env.E2E_COVERAGE_EMAIL ?? '');
	await page.getByLabel(say('login.password')).fill(process.env.E2E_COVERAGE_PASSWORD ?? '');
	await page.getByLabel(say('login.code')).fill(totp(secret));
	await page.getByRole('button', { name: say('login.title') }).click();
	await expect(page.getByRole('heading', { name: say('accounts.title') })).toBeVisible();
	const make = async (data: object) => {
		const response = await page.request.post('/api/v1/accounts', { data });
		expect(response.ok()).toBe(true);
		return (await response.json()).id as string;
	};
	const usd = { currency: 'USD' };
	// «Billetera» sorts first and has no data: given to the list, it would be its first row.
	await make({ ...usd, name: 'Billetera', kind: 'cash', namespace: 'billetera' });
	const visa = await make({
		...usd,
		name: 'Visa',
		kind: 'credit_card',
		namespace: 'visa',
		profile: 'bac-card'
	});
	const imported = await page.request.post(
		`/api/v1/accounts/${visa}/imports?file_name=statement.csv`,
		{
			data: fixture('bac-card/input.csv'),
			headers: { 'content-type': 'application/octet-stream' }
		}
	);
	expect(imported.ok()).toBe(true);
	const checking = await make({
		...usd,
		name: 'Corriente',
		kind: 'checking',
		namespace: 'corriente',
		profile: 'bac-account'
	});
	const ids: Record<string, string> = { checking };
	for (const name of ['Ahorro', 'Plazo']) {
		ids[name] = await make({
			...usd,
			name,
			kind: 'savings',
			namespace: name.toLowerCase(),
			profile: 'bac-account'
		});
	}
	for (const [account_id, date] of [
		[checking, '2026-06-01'],
		[ids.Plazo, '2026-05-01']
	]) {
		const legs = [{ account_id, amount_minor: -1500, statement_text: 'CAFE' }];
		const data = { date, description: 'CAFE', legs };
		expect((await page.request.post('/api/v1/transactions', { data })).status()).toBe(201);
	}
	session = await page.context().storageState();
	await page.close();
});

/** The import page on the pinned day, with the session; tall enough that nothing scrolls, so a move shows in the window. */
async function importPage(context: BrowserContext, width = 1280, height = 1600): Promise<Page> {
	await context.addCookies(session.cookies);
	const page = await context.newPage();
	await page.setViewportSize({ width, height });
	await page.clock.setFixedTime(new Date(`${TODAY}T12:00:00`));
	await page.goto('/import');
	return page;
}

const block = (page: Page) => page.getByRole('region', { name: say('import.coverage_title') });
/** The accounts' lines, every group's. */
const rows = (page: Page) => block(page).getByRole('listitem');
/** One state's lines, by the list the chip names. */
const group = (page: Page, delay: string) =>
	block(page).getByRole('list', { name: say(delay as never) });
const spaced = (texts: string[]) => texts.map((t) => t.replace(/\s+/g, ' ').trim());
/** A date as the page writes it, in the page's own Intl. */
const written = (page: Page, iso: string) =>
	page.evaluate(
		(iso) =>
			new Intl.DateTimeFormat('es-PA', {
				day: 'numeric',
				month: 'short',
				year: 'numeric',
				timeZone: 'UTC'
			}).format(new Date(`${iso}T00:00:00Z`)),
		iso
	);
const from = async (page: Page, iso: string) =>
	say('import.coverage_from', { date: await written(page, iso) });

test('the import page says from when to download each account, in the API order, without cash', async ({
	context
}) => {
	const page = await importPage(context);
	await expect(block(page).getByText(say('import.coverage_hint'))).toBeVisible();
	// The card's statement ends on 21 Apr: a week before. The others have no file: everything, whatever was entered by hand.
	expect(spaced(await rows(page).allInnerTexts())).toEqual(
		spaced([
			`Visa ${await from(page, '2026-04-14')}`,
			`Plazo ${say('import.coverage_from_start')}`,
			`Ahorro ${say('import.coverage_from_start')}`,
			`Corriente ${say('import.coverage_from_start')}`
		])
	);
	// Each under its state's chip, in the words of the coverage page.
	for (const [delay, name] of [
		['delay.late', 'Visa'],
		['delay.warning', 'Plazo'],
		['delay.no_data', 'Ahorro'],
		['delay.up_to_date', 'Corriente']
	]) {
		await expect(group(page, delay).getByRole('listitem')).toHaveText(new RegExp(`^${name}`));
	}
	expect(spaced(await block(page).locator('.chip').allInnerTexts())).toEqual([
		say('delay.late'),
		say('delay.warning'),
		say('delay.no_data'),
		say('delay.up_to_date')
	]);
	await expect(block(page).getByText('Billetera')).toHaveCount(0);
	// The ranges and gaps stay on the coverage page, one step away, with the same date.
	await block(page)
		.getByRole('link', { name: say('import.coverage_all') })
		.click();
	await expect(page).toHaveURL(/\/coverage$/);
	const visa = page.getByRole('row').filter({ hasText: 'Visa' });
	// Its date held together by no-break spaces (a narrow cell left «2026» alone on a line, round 1): the exact text,
	// since a text match reads them as plain spaces.
	const whole = (await written(page, '2026-04-14')).replaceAll(' ', '\u00a0');
	expect((await visa.locator('.next').textContent())?.trim()).toBe(
		say('coverage.export_from', { date: whole })
	);
	// Two lines, «Descarga desde» and the date, inside its cell at every table width: held on one line it ran out of the
	// cell from 1100 px, and wrapped freely it left «desde» alone at 600 and 900 (round 3).
	for (const width of [900, 1440]) {
		await page.setViewportSize({ width, height: 1000 });
		const [line, cell] = await visa
			.locator('.next')
			.evaluate((e) => [e.getBoundingClientRect(), e.parentElement!.getBoundingClientRect()]);
		const step = await visa
			.locator('.next')
			.evaluate((e) => parseFloat(getComputedStyle(e).lineHeight));
		expect(Math.round(line.height / step), `lines at ${width}`).toBe(2);
		expect(line.right, `inside its cell at ${width}`).toBeLessThanOrEqual(cell.right + 0.5);
	}
	// No line where no file was imported («Sin importaciones» says it), nor for cash, which reads none (round 2).
	for (const name of ['Ahorro', 'Billetera']) {
		await expect(page.getByRole('row').filter({ hasText: name }).locator('.next')).toHaveCount(0);
	}
	await page.close();
});

/** Starts recording, frame by frame, how much of the card's list shows when its lines change: a new answer replaces them
 * behind a fade, so no line comes, goes or moves in plain sight. A change made in a frame after this recorder's turn is
 * seen in the next one, the fade back already one frame in (0.58): what the frame before showed counts too. Returns once
 * it has seen a frame. */
async function watchSwap(page: Page) {
	await page.evaluate(() => {
		const w = window as unknown as { swaps: [number, number][]; frames: number };
		const fit = document.querySelector('[aria-labelledby="coverage-title"]')!.parentElement!;
		const lines = () => fit.querySelector('.table')?.textContent ?? '';
		const shade = () => Number(getComputedStyle(fit).opacity);
		let [last, before] = [lines(), shade()];
		w.swaps = [];
		w.frames = 0;
		const step = () => {
			const [now, shown] = [lines(), shade()];
			if (now !== last) w.swaps.push([before, shown]);
			[last, before] = [now, shown];
			if (++w.frames < 900 && !w.swaps.length) requestAnimationFrame(step);
		};
		requestAnimationFrame(step);
	});
	await page.waitForFunction(() => (window as unknown as { frames: number }).frames > 0);
}

/** The lines changed, and only while the list was faded out. */
async function expectSwapHidden(page: Page) {
	await page.waitForFunction(
		() => (window as unknown as { swaps: [number, number][] }).swaps.length > 0
	);
	const [[before, shown]] = await page.evaluate(
		() => (window as unknown as { swaps: [number, number][] }).swaps
	);
	expect(
		Math.min(before, shown),
		`opacity when the lines changed: ${before} → ${shown}`
	).toBeLessThan(0.1);
}

/** Imports the fixture into `account` from the page and checks its line follows without a reload, up to date and from a
 * week before the file's end (31 May), the drop zone moving as `moved` says. */
async function importInto(page: Page, account: string, moved: () => Promise<void>) {
	await page.getByLabel(say('import.choose')).setInputFiles(statement);
	const card = page.getByRole('article', { name: 'input.csv' });
	await card.getByLabel(say('file.account')).selectOption({ label: account });
	await expect(
		card.getByRole('button', { name: say('file.import_other', { count: lines }) })
	).toBeEnabled();
	await page.evaluate(() => ((window as unknown as { kept: boolean }).kept = true));
	await watchTop(page, 'label.drop', 'label.drop');
	await watchSwap(page);
	await card.getByRole('button', { name: say('file.import_other', { count: lines }) }).click();
	await expect(card.getByText(say('file.imported'))).toBeVisible();
	await expect(
		group(page, 'delay.up_to_date').getByRole('listitem').filter({ hasText: account })
	).toHaveText(spaced([`${account} ${await from(page, '2026-05-24')}`])[0], { useInnerText: true });
	expect(await page.evaluate(() => (window as unknown as { kept?: boolean }).kept)).toBe(true);
	await expectSwapHidden(page);
	await moved();
}

test('a confirmed import moves its account to its new state and date, and the drop zone glides', async ({
	context
}) => {
	// A phone: the emptied state's chip leaves its line, and the drop zone rises by it.
	const page = await importPage(context, 390, 1600);
	await expect(group(page, 'delay.no_data').getByRole('listitem')).toHaveCount(1);
	await importInto(page, 'Ahorro', async () => {
		await expectGlidedTop(page, 12);
		const tops = await page.evaluate(() =>
			(window as unknown as { tops: [number, number][] }).tops.map(([top]) => top)
		);
		expect(tops[0] - tops.at(-1)!, tops.map(Math.round).join(' ')).toBeGreaterThan(16);
	});
	await expect(group(page, 'delay.no_data')).toHaveCount(0);
	await page.close();
});

test('under reduced motion, the drop zone takes its new place behind a fade', async ({
	context
}) => {
	const page = await importPage(context, 390, 1600);
	await page.emulateMedia({ reducedMotion: 'reduce' });
	await expect(group(page, 'delay.warning').getByRole('listitem')).toHaveCount(1);
	await importInto(page, 'Plazo', async () => {
		await expectFadedTop(page);
		// It fades out with the card before it moves: going from shown to hidden in one frame read as a flash (round 1).
		const shades = await page.evaluate(() =>
			(window as unknown as { tops: [number, number][] }).tops.map(([, shown]) => shown)
		);
		const falls = shades.slice(1).map((shown, i) => shades[i] - shown);
		expect(Math.max(...falls), shades.map((v) => v.toFixed(2)).join(' ')).toBeLessThan(0.5);
	});
	await page.close();
});

test('a failed coverage read leaves the import usable and says so', async ({ context }) => {
	await context.addCookies(session.cookies);
	const page = await context.newPage();
	await page.route('**/api/v1/coverage*', (route) => route.fulfill({ status: 503 }));
	await page.goto('/import');
	await expect(block(page).getByText(say('coverage.failed'))).toBeVisible();
	await expect(rows(page)).toHaveCount(0);
	await expect(page.getByLabel(say('import.choose'))).toBeEnabled();
	await page.close();
});

test('on a phone the first nine accounts show on a line each, a line counts the rest, and the drop zone starts in sight', async ({
	context
}) => {
	await context.addCookies(session.cookies);
	const page = await context.newPage();
	await page.setViewportSize({ width: 390, height: 844 });
	// Twenty-one accounts with long names in three states, the most a phone's nine can hold: five late, two to check,
	// fourteen up to date. The API's answer stood in for, the same shape.
	const ids = Array.from(
		{ length: 21 },
		(_, n) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
	);
	const name = (n: number) => `Scheduled savings account number ${n + 1} at the bank`;
	const accounts = ids.map((id, n) => ({
		id,
		name: name(n),
		kind: 'savings',
		currency: 'USD',
		namespace: `ahorro-${n}`,
		profile: 'bac-account'
	}));
	const delay = (n: number) => (n < 5 ? 'late' : n < 7 ? 'warning' : 'up_to_date');
	const all = ids.map((account_id, n) => ({
		account_id,
		name: name(n),
		latest: '2026-04-01',
		days_since: 65,
		delay: delay(n),
		ranges: [{ from: '2026-03-01', to: '2026-12-28' }],
		gaps: [],
		export_from: '2026-12-21'
	}));
	// The ones up to date as a database sorts text, «10» before «8»: the card reads them as numbers.
	const items = [...all.slice(0, 7), ...all.slice(7).sort((a, b) => (a.name < b.name ? -1 : 1))];
	await page.route('**/api/v1/accounts', (route) => route.fulfill({ json: { items: accounts } }));
	await page.route('**/api/v1/coverage*', (route) =>
		route.fulfill({ json: { today: TODAY, items } })
	);
	await page.goto('/import');
	// Twenty-one lines in the lists, nine of them shown, the third state's chip with its first two (the others are
	// counted, hidden from sight and from the reader alike).
	await expect(block(page).locator('li')).toHaveCount(21);
	await expect(rows(page)).toHaveCount(9);
	await expect(block(page).locator('.chip:visible')).toHaveCount(3);
	await expect(
		block(page).getByText(say('import.coverage_more_other', { count: 12 }))
	).toBeVisible();
	await expect(group(page, 'delay.up_to_date').getByRole('listitem').locator('.name')).toHaveText([
		name(7),
		name(8)
	]);
	// Each account one line, its long name cut before its date, the date whole inside the card: a name over two lines
	// would take the drop zone out of the first screen.
	const date = await written(page, '2026-12-21');
	for (const row of await rows(page).all()) {
		const [height, step] = await row
			.locator('.name')
			.evaluate((e) => [
				e.getBoundingClientRect().height,
				parseFloat(getComputedStyle(e).lineHeight)
			]);
		expect(height, 'a name on one line').toBeLessThanOrEqual(step * 1.05);
		await expect(row.locator('.from')).toHaveText(say('import.coverage_from', { date }));
	}
	const card = await block(page).evaluate((e) => e.getBoundingClientRect().right);
	const ends = await rows(page)
		.locator('.from')
		.evaluateAll((all) =>
			all.map((e) => [e.getBoundingClientRect().right, e.scrollWidth - e.clientWidth])
		);
	for (const [right, cut] of ends) {
		expect(right, 'a date inside the card').toBeLessThanOrEqual(card);
		expect(cut, 'a date never cut').toBe(0);
	}
	// Its top in the first screen, 80 px of it above the bottom bar as round 2 of #477 left in English: nine rows took it
	// to 850 px of 844 (round 1).
	const top = await page.locator('label.drop').evaluate((e) => e.getBoundingClientRect().top);
	const bar = await page.locator('nav.bar').evaluate((e) => e.getBoundingClientRect().top);
	expect(top, `drop zone at ${top}, bottom bar at ${bar}`).toBeLessThan(bar - 80);
	// On the coverage page's phone cards the date's line sits under the ranges, in the values' column, the date whole:
	// held to a column's width it had none, a word a line under the label (round 1).
	await page.goto('/coverage');
	const cell = page
		.locator('tbody tr')
		.first()
		.locator(`td[data-label="${say('coverage.imported')}"]`);
	const [range, next] = await Promise.all(
		['div:not(.next)', '.next'].map((s) =>
			cell
				.locator(s)
				.first()
				.evaluate((e) => {
					const box = e.getBoundingClientRect();
					return {
						left: box.left,
						top: box.top,
						height: box.height,
						width: box.width,
						lines: box.height / parseFloat(getComputedStyle(e).lineHeight)
					};
				})
		)
	);
	expect(next.left, 'the line under the ranges').toBeCloseTo(range.left, 0);
	expect(next.width, 'the line as wide as its words').toBeGreaterThan(60);
	expect(next.lines, 'the line in two lines').toBeLessThanOrEqual(2.05);
	expect(next.top - (range.top + range.height), 'the line close under the ranges').toBeLessThan(8);
	await page.close();
});
