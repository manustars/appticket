-- The customer access new agents get (docs/domain-rules.md, "Customer access"; ADR 0012): all
-- customers, as every agent had before, unless the installation says none. Set in the product by
-- an agent with access to all customers who manages agents. An Administrator always gets access
-- to all customers, whatever it says (migration 0040).
ALTER TABLE installation_settings
    ADD COLUMN new_agents_have_all_customers boolean NOT NULL DEFAULT true;
