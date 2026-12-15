create role authenticator login password 'authpass' noinherit;
create role anon nologin;
create role app_user nologin;
grant anon, app_user to authenticator;

create schema api;
grant usage on schema api to anon, app_user;

create function api.current_owner() returns text language sql stable as $$
  select current_setting('request.jwt.claims', true)::json->>'sub'
$$;

create type api.category as enum ('food', 'travel', 'software', 'office', 'other');

create table api.merchants (
  id bigint generated always as identity primary key,
  name text not null unique,
  country char(2)
);

create table api.expenses (
  id bigint generated always as identity primary key,
  owner text not null default api.current_owner(),
  external_id text,
  spent_on date not null,
  amount numeric(12,2) not null check (amount > 0),
  currency char(3) not null default 'EUR',
  category api.category not null,
  merchant_id bigint references api.merchants(id),
  note text,
  tags text[] not null default '{}',
  receipt jsonb,
  created_at timestamptz not null default now(),
  fts tsvector generated always as (to_tsvector('english', coalesce(note, ''))) stored,
  unique (owner, external_id)
);

create table api.budgets (
  owner text not null default api.current_owner(),
  category api.category not null,
  monthly_limit numeric(12,2) not null,
  primary key (owner, category)
);

alter table api.expenses enable row level security;
alter table api.budgets enable row level security;
create policy own_expenses on api.expenses to app_user
  using (owner = api.current_owner()) with check (owner = api.current_owner());
create policy own_budgets on api.budgets to app_user
  using (owner = api.current_owner()) with check (owner = api.current_owner());

grant select, insert, update, delete on api.expenses, api.budgets to app_user;
grant select, insert on api.merchants to app_user;
grant select on api.merchants to anon;

create function api.monthly_summary(month date)
returns table (category api.category, total numeric, n bigint)
language sql stable as $$
  select category, sum(amount), count(*)
  from api.expenses
  where date_trunc('month', spent_on) = date_trunc('month', month)
  group by category order by 2 desc
$$;

create function api.over_budget(month date)
returns table (category api.category, spent numeric, monthly_limit numeric)
language sql stable as $$
  select b.category, coalesce(sum(e.amount), 0), b.monthly_limit
  from api.budgets b
  left join api.expenses e on e.category = b.category
    and date_trunc('month', e.spent_on) = date_trunc('month', month)
  group by b.category, b.monthly_limit
  having coalesce(sum(e.amount), 0) > b.monthly_limit
$$;

grant execute on all functions in schema api to app_user;
