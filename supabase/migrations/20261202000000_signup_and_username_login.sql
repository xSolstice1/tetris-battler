-- Sign-up with a username, and signing in with a username or an email.
--
-- Sign-up is one form (username, email, password): the client checks the name is free
-- (username_available), then signs up with the username in the user's metadata, and the
-- trigger below claims it in profiles straight away (so nobody takes it while the email
-- waits for confirmation). Guests are never given a profile.
--
-- Signing in by username: login_email() checks the username and password and, only when
-- they match, says which email to sign in with; the client then signs in normally (so
-- Auth's own per-IP limits still apply). Wrong guesses are limited per username, and an
-- unknown name and a wrong password look the same, so neither emails nor accounts leak.

create function public.username_available(p_username text)
returns boolean
language sql stable security definer set search_path = ''
as $$
  select p_username ~ '^[A-Za-z0-9_]{3,16}$'
     and lower(p_username) not like 'guest%'
     and not exists (select 1 from public.profiles where lower(username) = lower(p_username))
$$;

revoke all on function public.username_available(text) from public;
grant execute on function public.username_available(text) to anon, authenticated;

-- Claims the username a member signed up with. A clash (two sign-ups racing for one name)
-- must not fail the sign-up itself: the member is then asked for another name in-game.
create function private.claim_username()
returns trigger
language plpgsql security definer set search_path = ''
as $$
declare
  wanted text := new.raw_user_meta_data ->> 'username';
begin
  if coalesce(new.is_anonymous, false) or wanted is null then
    return new;
  end if;
  begin
    insert into public.profiles (id, username) values (new.id, wanted)
    on conflict (id) do nothing;
  exception when unique_violation or check_violation then
    null;
  end;
  return new;
end;
$$;

revoke all on function private.claim_username() from public;

create trigger claim_username
  after insert on auth.users
  for each row execute function private.claim_username();

create table private.login_attempts (
  username text primary key,
  failures integer not null default 0,
  window_start timestamptz not null default now()
);

-- The email to sign in with for this username and password, or null (no such member, or
-- the wrong password). Raises after 5 wrong guesses for a name within 15 minutes.
create function public.login_email(p_username text, p_password text)
returns text
language plpgsql volatile security definer set search_path = ''
as $$
declare
  key text := lower(coalesce(p_username, ''));
  attempts private.login_attempts;
  found_email text;
  hash text;
begin
  if key !~ '^[a-z0-9_]{3,16}$' or p_password is null or length(p_password) > 72 then
    return null;
  end if;

  select * into attempts from private.login_attempts where username = key;
  if found and attempts.window_start > now() - interval '15 minutes' and attempts.failures >= 5 then
    raise exception 'too many attempts: try again in a few minutes' using errcode = '54000';
  end if;

  select u.email, u.encrypted_password into found_email, hash
  from public.profiles p
  join auth.users u on u.id = p.id
  where lower(p.username) = key and not coalesce(u.is_anonymous, false) and u.deleted_at is null;

  if hash is not null and hash <> '' and extensions.crypt(p_password, hash) = hash then
    delete from private.login_attempts where username = key;
    return found_email;
  end if;

  insert into private.login_attempts as a (username, failures, window_start) values (key, 1, now())
  on conflict (username) do update
    set failures = case when a.window_start > now() - interval '15 minutes' then a.failures + 1 else 1 end,
        window_start = case when a.window_start > now() - interval '15 minutes' then a.window_start else now() end;
  return null;
end;
$$;

revoke all on function public.login_email(text, text) from public;
grant execute on function public.login_email(text, text) to anon, authenticated;
