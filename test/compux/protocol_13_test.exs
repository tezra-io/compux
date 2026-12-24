defmodule Compux.Protocol13Test do
  # Protocol 13: every `windows` row, and a `select_target` reply, name the
  # application that owns the window by what its process's code signature proves
  # (PROTOCOL.md §10). `app_identity/1` is the one reading of that field a caller
  # makes, so a shape the helper never sends is an error here, not a guess.
  use ExUnit.Case, async: true

  alias Compux.Protocol

  @notes %{"bundle_id" => "com.example.notes", "team_id" => "A1B2C3D4E5", "apple" => false}

  defp row(identity) do
    %{"id" => 20, "app" => "Notes", "title" => "Groceries", "identity" => identity}
  end

  test "this library speaks protocol 13" do
    assert Protocol.protocol_version() == 13
  end

  describe "app_identity/1" do
    test "reads a windows row's identity as the helper sent it" do
      assert Protocol.app_identity(row(@notes)) == {:ok, @notes}
    end

    test "reads a select_target reply's identity the same way" do
      reply = %{"target_id" => "t1", "app" => "Notes", "identity" => @notes}

      assert Protocol.app_identity(reply) == {:ok, @notes}
    end

    test "an Apple platform binary has no team, and code outside a bundle no bundle id" do
      apple = %{"bundle_id" => "com.apple.iCal", "team_id" => nil, "apple" => true}
      tool = %{"bundle_id" => nil, "team_id" => "A1B2C3D4E5", "apple" => false}

      assert Protocol.app_identity(row(apple)) == {:ok, apple}
      assert Protocol.app_identity(row(tool)) == {:ok, tool}
    end

    # The helper proves an identity only where Apple's anchor or a team vouches
    # for its bundle id, so one with neither is a helper this library does not
    # speak to, never a bundle id to trust.
    test "an identity neither Apple nor a team vouches for is refused" do
      ad_hoc = %{"bundle_id" => "com.apple.iCal", "team_id" => nil, "apple" => false}

      assert {:error, reason} = Protocol.app_identity(row(ad_hoc))
      assert reason =~ "identity"
    end

    test "null is an identity nothing proved" do
      assert Protocol.app_identity(row(nil)) == {:ok, nil}
    end

    test "anything but a reply is refused with a reason, never raised on" do
      for bad <- [nil, "identity", [identity: nil]] do
        assert {:error, reason} = Protocol.app_identity(bad), inspect(bad)
        assert reason =~ "reply"
      end
    end

    test "a reply without the field is from a helper before protocol 13" do
      assert {:error, reason} = Protocol.app_identity(%{"id" => 20, "app" => "Notes"})
      assert reason =~ "protocol 13"
    end

    test "any other shape is refused, never read in part" do
      for bad <- [
            "com.example.notes",
            Map.delete(@notes, "team_id"),
            Map.put(@notes, "name", "Notes"),
            %{@notes | "apple" => "false"},
            %{@notes | "bundle_id" => ""},
            %{@notes | "bundle_id" => "com.example notes"},
            %{@notes | "team_id" => "A1B2\nC3D4E5"},
            %{@notes | "bundle_id" => String.duplicate("a", 256)},
            %{@notes | "team_id" => 42}
          ] do
        assert {:error, reason} = Protocol.app_identity(row(bad)), inspect(bad)
        assert reason =~ "identity"
      end
    end

    test "an identifier at the length bound is read" do
      long = %{@notes | "bundle_id" => String.duplicate("a", 255)}

      assert Protocol.app_identity(row(long)) == {:ok, long}
    end
  end

  # Protocol 13 binds a window in one of two modes (PROTOCOL.md §10.2), named at
  # every selection and never defaulted: what may be done in somebody's window is
  # decided where it is bound.
  describe "binding modes" do
    test "select_target names one of the two modes, and nothing reads another" do
      for mode <- ~w(semantic visual) do
        params = %{"action" => "select_target", "window_id" => 20, "mode" => mode}

        assert Protocol.validate(params) ==
                 {:ok, %{"action" => "select_target", "window_id" => 20, "mode" => mode}}
      end

      assert {:error, reason} =
               Protocol.validate(%{"action" => "select_target", "window_id" => 20})

      assert reason =~ "requires mode"

      for bad <- ["pixels", "Semantic", :semantic, true] do
        params = %{"action" => "select_target", "window_id" => 20, "mode" => bad}
        assert {:error, reason} = Protocol.validate(params), inspect(bad)
        assert reason =~ "mode"
      end
    end

    test "windows may name the mode it lists for, and a semantic listing no display" do
      assert Protocol.validate(%{"action" => "windows", "mode" => "semantic"}) ==
               {:ok, %{"action" => "windows", "mode" => "semantic"}}

      assert Protocol.validate(%{"action" => "windows", "mode" => "visual", "display" => 1}) ==
               {:ok, %{"action" => "windows", "mode" => "visual", "display" => 1}}

      assert {:error, reason} =
               Protocol.validate(%{"action" => "windows", "mode" => "semantic", "display" => 1})

      assert reason =~ "display"

      assert {:error, reason} = Protocol.validate(%{"action" => "windows", "mode" => "pixels"})
      assert reason =~ "mode"
    end

    test "a semantic binding's refusals are named with the rest" do
      for code <- ~w(visual_binding_required semantic_binding_unavailable) do
        assert code in Protocol.refusals(), code
      end
    end

    test "target_mode/1 reads a binding's mode from its selection, a receipt or an action's reply" do
      assert Protocol.target_mode(%{"target_id" => "t1", "target_mode" => "semantic"}) ==
               {:ok, :semantic}

      assert Protocol.target_mode(%{"dispatch" => "sent", "target_mode" => "visual"}) ==
               {:ok, :visual}

      assert Protocol.target_mode(%{"ok" => true, "receipt" => %{"target_mode" => "semantic"}}) ==
               {:ok, :semantic}

      assert {:error, reason} =
               Protocol.target_mode(%{"target_id" => "t1", "target_mode" => "pixels"})

      assert reason =~ "target_mode"

      # One name for one fact: a selection's mode is `target_mode`, never `mode`.
      assert {:error, reason} = Protocol.target_mode(%{"target_id" => "t1", "mode" => "semantic"})
      assert reason =~ "protocol-13"

      assert {:error, reason} =
               Protocol.target_mode(%{"ok" => true, "receipt" => %{"dispatch" => "sent"}})

      assert reason =~ "named no window"

      assert {:error, reason} = Protocol.target_mode("semantic")
      assert reason =~ "map"
    end
  end
end
