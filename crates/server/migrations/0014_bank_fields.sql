-- What a bank prints on each movement besides its date, amount and text: the running balance after it, the bank's
-- reference and the bank's code for the kind of movement, kept as printed. The balance lets an import check that no
-- movement is missing between two rows. The original amount and currency stay empty until a bank prints them (a card
-- purchase abroad). None of these feed `external_id`, so movements already stored keep theirs.
alter table legs
    add column bank_balance_minor bigint,
    add column bank_reference text check (bank_reference <> ''),
    add column bank_type_code text check (bank_type_code <> ''),
    add column original_amount_minor bigint,
    add column original_currency char(3) check (original_currency ~ '^[A-Z]{3}$'),
    add constraint legs_original_amount_and_currency
        check ((original_amount_minor is null) = (original_currency is null));

-- What an import did with those fields: known movements it filled in, known movements where the bank now prints a
-- different value than the one stored (never overwritten), and the balance links and breaks it found. Empty on
-- imports made before this.
alter table import_batches
    add column filled integer check (filled >= 0),
    add column conflicts integer check (conflicts >= 0),
    add column chain_links integer check (chain_links >= 0),
    add column chain_breaks integer check (chain_breaks >= 0);
