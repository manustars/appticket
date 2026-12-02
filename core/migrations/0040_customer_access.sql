-- Customer access (docs/domain-rules.md, "Customer access"; ADR 0012): every agent may see and
-- act on all customers, or on a list of them.

-- Agents who are there when the installation upgrades keep access to all customers, and so does
-- every agent made without saying otherwise.
ALTER TABLE agents ADD COLUMN all_customers boolean NOT NULL DEFAULT true;

-- The list of an agent without access to all customers; an empty list is access to none. The
-- link goes with the agent or the customer, which the core never removes.
CREATE TABLE agent_customers (
    agent_id     uuid NOT NULL REFERENCES agents (id) ON DELETE CASCADE,
    customer_id  uuid NOT NULL REFERENCES customers (id) ON DELETE CASCADE,
    PRIMARY KEY (agent_id, customer_id)
);

CREATE INDEX agent_customers_customer ON agent_customers (customer_id);

-- The Administrator always has access to all customers, as the Administrator role always allows
-- every permission (migration 0012): the help desk can never lose the ability to administer
-- itself.
CREATE FUNCTION administrators_have_all_customers() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT NEW.all_customers
       AND EXISTS (SELECT 1 FROM roles WHERE id = NEW.role_id AND is_administrator) THEN
        RAISE EXCEPTION 'an Administrator has access to all customers'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER administrators_have_all_customers
    AFTER INSERT OR UPDATE OF role_id, all_customers ON agents
    FOR EACH ROW EXECUTE FUNCTION administrators_have_all_customers();

-- A list belongs to an agent without access to all customers: an Administrator, or anyone with
-- access to all customers, has none. The agent is locked whatever their flag, so that the two never
-- miss each other: a change to all customers under way is waited for and then read, and one that
-- comes later waits for the list and then clears it.
CREATE FUNCTION agent_customers_are_a_list() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    has_all boolean;
BEGIN
    SELECT all_customers INTO has_all FROM agents WHERE id = NEW.agent_id FOR SHARE;
    IF has_all THEN
        RAISE EXCEPTION 'an agent with access to all customers has no list of customers'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER agent_customers_are_a_list
    AFTER INSERT OR UPDATE OF agent_id ON agent_customers
    FOR EACH ROW EXECUTE FUNCTION agent_customers_are_a_list();

-- Access to all customers leaves no list behind, however it is given.
CREATE FUNCTION all_customers_clear_the_list() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM agent_customers WHERE agent_id = NEW.id;
    RETURN NULL;
END;
$$;

CREATE TRIGGER agents_with_all_customers_have_no_list
    AFTER UPDATE OF all_customers ON agents
    FOR EACH ROW WHEN (NEW.all_customers AND NOT OLD.all_customers)
    EXECUTE FUNCTION all_customers_clear_the_list();
