// The import page says what to download from the bank first, against a real server (see run.sh): the accounts with a
// bank file, the most behind first as the API orders them, the up-to-date ones in one line, cash never; a confirmed
// import moves its account out of the list without a reload, and what follows moves with it, never in a frame. Its own
// user, and a clock pinned to 5 Jun 2026: the card's fixture ends on 21 Apr (late), the checking account has a movement
// of 1 Jun (up to date), the two savings accounts nothing yet.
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
	const legs = [{ account_id: checking, amount_minor: -1500, statement_text: 'CAFE' }];
	const data = { date: '2026-06-01', description: 'CAFE', legs };
	expect((await page.request.post('/api/v1/transactions', { data })).status()).toBe(201);
	for (const name of ['Ahorro', 'Plazo']) {
		await make({
			...usd,
			name,
			kind: 'savings',
			namespace: name.toLowerCase(),
			profile: 'bac-account'
		});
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
const rows = (page: Page) => block(page).getByRole('listitem');
const spaced = (texts: string[]) => texts.map((t) => t.replace(/\s+/g, ' ').trim());
const current = (page: Page) => block(page).locator('.current');

test('the import page lists what to download first, in the API order, without cash', async ({
	context
}) => {
	const page = await importPage(context);
	await expect(rows(page)).toHaveCount(3);
	expect(spaced(await rows(page).allInnerTexts())).toEqual(
		spaced([
			`${say('delay.late')} Visa ${say('import.coverage_days_other', { count: 45 })}`,
			`${say('delay.no_data')} Ahorro`,
			`${say('delay.no_data')} Plazo`
		])
	);
	await expect(current(page)).toHaveText(`${say('delay.up_to_date')} Corriente`, {
		useInnerText: true
	});
	await expect(block(page).getByText('Billetera')).toHaveCount(0);
	// The ranges and gaps stay on the coverage page, one step away.
	await block(page)
		.getByRole('link', { name: say('import.coverage_all') })
		.click();
	await expect(page).toHaveURL(/\/coverage$/);
	await page.close();
});

/** Starts recording, frame by frame, how much of the card's list shows when its rows change: a new answer replaces them
 * behind a fade, so no row comes or goes in plain sight. A change made in a frame after this recorder's turn is seen in
 * the next one, the fade back already one frame in (0.58): what the frame before showed counts too. Returns once it has
 * seen a frame. */
async function watchSwap(page: Page) {
	await page.evaluate(() => {
		const w = window as unknown as { swaps: [number, number][]; frames: number };
		const fit = document.querySelector('[aria-labelledby="coverage-title"]')!.parentElement!;
		const count = () => fit.querySelectorAll('li').length;
		const shade = () => Number(getComputedStyle(fit).opacity);
		let [last, before] = [count(), shade()];
		w.swaps = [];
		w.frames = 0;
		const step = () => {
			const [now, shown] = [count(), shade()];
			if (now !== last) w.swaps.push([before, shown]);
			[last, before] = [now, shown];
			if (++w.frames < 900 && !w.swaps.length) requestAnimationFrame(step);
		};
		requestAnimationFrame(step);
	});
	await page.waitForFunction(() => (window as unknown as { frames: number }).frames > 0);
}

/** The rows changed, and only while the list was faded out. */
async function expectSwapHidden(page: Page) {
	await page.waitForFunction(
		() => (window as unknown as { swaps: [number, number][] }).swaps.length > 0
	);
	const [[before, shown]] = await page.evaluate(
		() => (window as unknown as { swaps: [number, number][] }).swaps
	);
	expect(
		Math.min(before, shown),
		`opacity when the rows changed: ${before} → ${shown}`
	).toBeLessThan(0.1);
}

/** Imports the fixture into `account` from the page and checks the list follows without a reload, the drop zone moving as
 * `moved` says. */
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
	await expect(rows(page).filter({ hasText: account })).toHaveCount(0);
	await expect(current(page)).toContainText(account);
	expect(await page.evaluate(() => (window as unknown as { kept?: boolean }).kept)).toBe(true);
	await expectSwapHidden(page);
	await moved();
}

test('a confirmed import takes its account out of the list, and the drop zone glides', async ({
	context
}) => {
	const page = await importPage(context);
	await expect(rows(page)).toHaveCount(3);
	await importInto(page, 'Ahorro', () => expectGlidedTop(page, 12));
	await page.close();
});

test('under reduced motion, the drop zone takes its new place behind a fade', async ({
	context
}) => {
	const page = await importPage(context);
	await page.emulateMedia({ reducedMotion: 'reduce' });
	await expect(rows(page)).toHaveCount(2);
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

test('on a phone the five most behind show, a line counts the rest, and the drop zone starts in sight', async ({
	context
}) => {
	await context.addCookies(session.cookies);
	const page = await context.newPage();
	await page.setViewportSize({ width: 390, height: 844 });
	// Twenty-one accounts with long names, nine of them late and twelve up to date: the API's answer stood in for, the
	// same shape, the accounts up to date last to first.
	const ids = Array.from(
		{ length: 21 },
		(_, n) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
	);
	// The late ones as they were (one digit), the ones up to date numbered 1 to 12, so text order and number order differ.
	const name = (n: number) =>
		n < 9
			? `Scheduled savings account number ${n + 1} at the bank`
			: `Scheduled deposit account number ${n - 8} at the bank`;
	const accounts = ids.map((id, n) => ({
		id,
		name: name(n),
		kind: 'savings',
		currency: 'USD',
		namespace: `ahorro-${n}`,
		profile: 'bac-account'
	}));
	const late = (n: number) => n < 9;
	const item = (account_id: string, n: number) => ({
		account_id,
		name: name(n),
		latest: late(n) ? '2026-04-01' : '2026-06-01',
		days_since: late(n) ? 65 : 4,
		delay: late(n) ? 'late' : 'up_to_date',
		ranges: [],
		gaps: []
	});
	const all = ids.map(item);
	const items = [...all.slice(0, 9), ...all.slice(9).reverse()];
	await page.route('**/api/v1/accounts', (route) => route.fulfill({ json: { items: accounts } }));
	await page.route('**/api/v1/coverage*', (route) =>
		route.fulfill({ json: { today: TODAY, items } })
	);
	await page.goto('/import');
	// Nine rows in the list, five of them shown (the others are counted, hidden from sight and from the reader alike).
	await expect(block(page).locator('li')).toHaveCount(9);
	await expect(rows(page)).toHaveCount(5);
	await expect(
		block(page).getByText(say('import.coverage_more_other', { count: 4 }))
	).toBeVisible();
	// The names up to date in two lines at most, each name on one: a long name that wrapped inside its box counted as one
	// line for the limit, four lines in all (round 3).
	const lines = await current(page)
		.locator('.name')
		.evaluate((e) => e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight));
	expect(lines).toBeLessThanOrEqual(2.05);
	// Its top in the first screen, 80 px of it above the bottom bar as round 2 left in English: nine rows took it to 850 px
	// of 844 (round 1), and twelve names up to date would add their lines.
	const top = await page.locator('label.drop').evaluate((e) => e.getBoundingClientRect().top);
	const bar = await page.locator('nav.bar').evaluate((e) => e.getBoundingClientRect().top);
	expect(top, `drop zone at ${top}, bottom bar at ${bar}`).toBeLessThan(bar - 80);
	// The names up to date by their number, each held whole with the comma after it: a comma alone began a line, and 10
	// came before 2 (round 2).
	const wholes = Array.from({ length: 12 }, (_, k) => name(k + 9) + (k < 10 ? ',' : ''));
	expect(await current(page).locator('.whole').allTextContents()).toEqual(wholes);
	await page.close();
});
