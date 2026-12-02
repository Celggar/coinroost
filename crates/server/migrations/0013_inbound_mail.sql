-- Mail a bank sent, delivered to the household by a mail router (a Cloudflare Email Worker, a script in the user's
-- own mailbox, a pipe from a mail server) with a `mail` token. That token can only deliver: every other route refuses
-- it, so a router that leaks it gives away no reading and no writing. The message is kept as it arrived, once per
-- Message-ID; reading statements and alerts out of it comes later and never needs the mail sent again.
alter table api_tokens drop constraint api_tokens_scope_check;
alter table api_tokens add constraint api_tokens_scope_check check (scope in ('read', 'write', 'mail'));

create table inbound_mail (
    id uuid primary key default gen_random_uuid(),
    household_id uuid not null references households (id),
    -- The Message-ID header as written, or `sha256:<hex of the message>` for a message that has none.
    message_id text not null check (length(message_id) between 1 and 998),
    raw bytea not null check (length(raw) between 1 and 26214400),
    received_at timestamptz not null default now(),
    -- The token that delivered it; kept when the token is revoked, cleared when it is deleted.
    token_id uuid references api_tokens (id) on delete set null,
    unique (household_id, message_id)
);

create index inbound_mail_household_received on inbound_mail (household_id, received_at desc);
