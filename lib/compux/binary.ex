defmodule Compux.Binary do
  @moduledoc """
  Resolves the `compux` sidecar executable for the host.

  Resolution order:

    1. **Dev build** — when `COMPUX_BUILD` is set, the local
       `native/compux/target/release/compux` (the `cargo build` loop).
    2. **Cached download** — otherwise a per-target release artifact, downloaded once
       from the GitHub release and verified against the committed sha256 in
       `checksum-compux.exs`: a zipped, signed `Fermix Computer Use.app` on macOS
       (extracted with `ditto` so its code signature survives) or, on Linux, a
       tarball of the bare helper and its X11 badge (`compux-indicator-x11`), which
       the helper spawns from its own directory. The resolved path is the helper.

  This is the standalone-consumer path. An embedder that manages its own signed
  install (verifying provenance itself) should skip this and pass an explicit
  `:binary_path` to `Compux.start/1`.

  The sha256 map is baked in at compile time (rustler_precompiled-style), so every
  download is checksum-verified. `:fetcher`, `:checksums`, and `:cache_dir` are
  injectable for tests; production uses `:httpc` + the baked checksums + the user
  cache dir.

  Each version downloads into its own `<cache>/<version>/<target>/` and stays there.
  `prune/1` removes the other versions from a cache dir the caller names; nothing
  here prunes on its own.
  """

  @command "compux"
  # The macOS bundle around the helper. System Settings names the helper's row after
  # this folder, so it is the helper's own name, never plain "Fermix".
  @app_bundle "Fermix Computer Use.app"
  # The badge a Linux helper shows over a bound window, from its own directory.
  @indicator "compux-indicator-x11"
  @release_base "https://github.com/tezra-io/compux/releases/download"

  # Bound the release download so a hung/slow fetch can't block the caller forever
  # (e.g. a setup-page "installing…" spinner that never resolves). The artifact is
  # small; these are generous.
  @connect_timeout_ms 15_000
  @download_timeout_ms 120_000

  # The deepest the bundle delete (`prune/1`, and replacing a bundle) walks. A download
  # is five deep (`<target>/<bundle>/Contents/MacOS/compux`); past this the delete
  # stops with `:too_deep`, and what it had already removed stays removed.
  @max_remove_depth 16

  @checksum_file Path.expand(Path.join([__DIR__, "..", "..", "checksum-compux.exs"]))
  @external_resource @checksum_file
  @checksums (case File.read(@checksum_file) do
                {:ok, contents} when byte_size(contents) > 0 ->
                  case Code.eval_string(contents) do
                    {%{} = map, _binding} -> map
                    _other -> %{}
                  end

                _absent_or_empty ->
                  %{}
              end)

  @source_root Path.expand(Path.join([__DIR__, "..", ".."]))

  @doc """
  The host target string used to select an artifact, e.g. `"macos-aarch64"`.
  Only Apple-Silicon macOS and x86_64 Linux are supported; anything else is a
  loud `{:error, {:unsupported_target, os, arch}}`.
  """
  @spec target() :: {:ok, String.t()} | {:error, term()}
  def target do
    with {:ok, os} <- host_os(),
         {:ok, arch} <- host_arch() do
      case {os, arch} do
        {"macos", "aarch64"} -> {:ok, "macos-aarch64"}
        {"linux", "x86_64"} -> {:ok, "linux-x86_64"}
        {os, arch} -> {:error, {:unsupported_target, os, arch}}
      end
    end
  end

  @doc "Resolve the sidecar path, raising with a clear message on failure."
  @spec path!(keyword()) :: String.t()
  def path!(opts \\ []) do
    case path(opts) do
      {:ok, resolved} ->
        resolved

      {:error, reason} ->
        raise "compux: cannot resolve the sidecar binary (#{inspect(reason)}). " <>
                "Set COMPUX_BUILD=1 to build from source, or install a release."
    end
  end

  @doc "Resolve the sidecar path (see the moduledoc for the order)."
  @spec path(keyword()) :: {:ok, String.t()} | {:error, term()}
  def path(opts \\ []) do
    if dev_build?() do
      dev_build_path()
    else
      ensure_downloaded(opts)
    end
  end

  @doc """
  Resolve the sidecar path WITHOUT downloading: the `COMPUX_BUILD` dev build if
  set, else the cached download if already present, else `{:error, :not_cached}`.

  Use this for a side-effect-free "is it installed?" check on a hot path (a status
  read must never trigger a network fetch); use `path/1` when a download-if-absent
  is acceptable (e.g. at spawn time, after readiness is already gated).
  """
  @spec cached_path(keyword()) :: {:ok, String.t()} | {:error, term()}
  def cached_path(opts \\ []) do
    if dev_build?(), do: dev_build_path(), else: cached_download(opts)
  end

  defp cached_download(opts) do
    with {:ok, target} <- target() do
      cache = cache_path(opts, target)
      if File.regular?(cache), do: {:ok, cache}, else: {:error, :not_cached}
    end
  end

  @doc "The local `cargo build --release` output path (the dev loop target)."
  @spec dev_build_path() :: {:ok, String.t()} | {:error, term()}
  def dev_build_path do
    candidate = Path.join([@source_root, "native", "compux", "target", "release", @command])

    if File.regular?(candidate),
      do: {:ok, candidate},
      else: {:error, {:dev_build_missing, candidate}}
  end

  @typedoc """
  An entry `prune/1` could not remove, and why. In the first two reasons, `path` is
  the file or folder inside the entry that refused:

    * `{:app_management_denied, path, posix}` for `:eperm`/`:eacces` on macOS
      (deleting a registered, signed `.app` is guarded by App Management);
    * `{:remove_failed, path, reason}` for any other refusal, and for every refusal
      on another system, including `:too_deep` for a tree deeper than any download;
    * `{:stat_failed, reason}` when the entry itself could not be read;
    * `{:list_failed, reason}` when `cache_dir` could not be listed.
  """
  @type prune_failure :: {String.t(), term()}

  @doc """
  Remove every other version's artifacts from a cache dir, keeping this library's own.

  macOS can resolve the helper's bundle id to any copy still on disk, so a version
  left behind can keep an old name showing in System Settings. This lists
  `:cache_dir` once and removes each top-level entry that is a directory (never a
  symlink, so nothing outside `cache_dir` is reached), whose name parses as a
  version, and that is not this library's version. Every other entry is left alone.
  It never downloads.

  `:cache_dir` is required (`ArgumentError` without it): the shared default user
  cache may hold a version another consumer pins, so it is never pruned implicitly.
  The `:compux` application must be loaded (`ArgumentError` otherwise): its version
  is the one kept.

  Returns `{:ok, removed_paths}`, `{:ok, []}` for an empty or missing dir, or, when
  any removal fails, `{:error, %{removed: removed_paths, failed: failures}}` (see
  `t:prune_failure/0`). Anything already gone, removed meanwhile by another process,
  is not a failure. It does not raise on an I/O error.
  """
  @spec prune(keyword()) ::
          {:ok, [String.t()]}
          | {:error, %{removed: [String.t()], failed: [prune_failure()]}}
  def prune(opts) when is_list(opts) do
    cache_dir = prune_cache_dir!(opts)
    current = loaded_version!()

    case File.ls(cache_dir) do
      {:ok, names} -> prune_versions(cache_dir, names, current)
      {:error, :enoent} -> {:ok, []}
      {:error, reason} -> {:error, %{removed: [], failed: [{cache_dir, {:list_failed, reason}}]}}
    end
  end

  defp prune_cache_dir!(opts) do
    case Keyword.fetch(opts, :cache_dir) do
      {:ok, dir} when is_binary(dir) and dir != "" ->
        dir

      _absent ->
        raise ArgumentError,
              "Compux.Binary.prune/1 needs an explicit :cache_dir; the shared default " <>
                "cache may hold a version another consumer pins"
    end
  end

  # Unloaded, the version reads "" and every version folder, the current one
  # included, would look like another's.
  defp loaded_version! do
    case version() do
      "" ->
        raise ArgumentError,
              "Compux.Binary.prune/1 needs the :compux application loaded: its own " <>
                "version is the one kept"

      current ->
        current
    end
  end

  defp prune_versions(cache_dir, names, current) do
    outcomes =
      names
      |> Enum.filter(&other_version?(&1, current))
      |> Enum.sort()
      |> Enum.map(&prune_entry(Path.join(cache_dir, &1)))

    removed = for {:removed, path} <- outcomes, do: path
    failed = for {:failed, failure} <- outcomes, do: failure

    if failed == [],
      do: {:ok, removed},
      else: {:error, %{removed: removed, failed: failed}}
  end

  defp other_version?(name, current),
    do: name != current and match?({:ok, _}, Version.parse(name))

  # lstat, never stat: a symlink is skipped, not followed out of the cache dir.
  defp prune_entry(path) do
    case File.lstat(path) do
      {:ok, %File.Stat{type: :directory}} -> remove_version_dir(path)
      {:ok, %File.Stat{}} -> :skipped
      {:error, :enoent} -> :skipped
      {:error, reason} -> {:failed, {path, {:stat_failed, reason}}}
    end
  end

  defp remove_version_dir(path) do
    case remove_dir(path, 0) do
      :ok -> {:removed, path}
      {:error, reason, file} -> {:failed, {path, removal_failure(file, reason)}}
    end
  end

  # App Management is macOS's gate; anywhere else the same refusal is a plain one.
  defp removal_failure(file, posix) when posix in [:eperm, :eacces] do
    if :os.type() == {:unix, :darwin},
      do: {:app_management_denied, file, posix},
      else: {:remove_failed, file, posix}
  end

  defp removal_failure(file, reason), do: {:remove_failed, file, reason}

  # Depth-first, stopping at the first refusal and naming the file that refused.
  # `File.rm_rf/1` carries on past a refusal and reports only its top folder as not
  # empty, which would hide an App Management denial inside a bundle. lstat again:
  # a symlink inside is removed, never followed.
  defp remove_tree(path, depth) when depth > @max_remove_depth, do: {:error, :too_deep, path}

  defp remove_tree(path, depth) do
    case File.lstat(path) do
      {:ok, %File.Stat{type: :directory}} -> remove_dir(path, depth)
      {:ok, %File.Stat{}} -> removed(File.rm(path), path)
      {:error, reason} -> removed({:error, reason}, path)
    end
  end

  defp remove_dir(path, depth) do
    case File.ls(path) do
      {:ok, names} ->
        with :ok <- remove_children(path, names, depth), do: removed(File.rmdir(path), path)

      {:error, reason} ->
        removed({:error, reason}, path)
    end
  end

  defp remove_children(path, names, depth) do
    Enum.reduce_while(names, :ok, fn name, :ok ->
      case remove_tree(Path.join(path, name), depth + 1) do
        :ok -> {:cont, :ok}
        {:error, _reason, _file} = refused -> {:halt, refused}
      end
    end)
  end

  # Already gone (another process removed it meanwhile) is removed.
  defp removed(:ok, _path), do: :ok
  defp removed({:error, :enoent}, _path), do: :ok
  defp removed({:error, reason}, path), do: {:error, reason, path}

  # --- internals ------------------------------------------------------------

  defp dev_build? do
    case System.get_env("COMPUX_BUILD") do
      value when value in [nil, "", "0", "false"] -> false
      _set -> true
    end
  end

  defp ensure_downloaded(opts) do
    with {:ok, target} <- target() do
      exec = cache_path(opts, target)
      if File.regular?(exec), do: {:ok, exec}, else: download(target, opts)
    end
  end

  defp download(target, opts) do
    checksums = Keyword.get(opts, :checksums, @checksums)
    fetch = Keyword.get(opts, :fetcher, &default_fetch/1)

    with {:ok, expected} <- expected_sha(checksums, target),
         {:ok, archive} <- fetch.(artifact_url(target)),
         :ok <- verify(archive, expected),
         :ok <- extract(target, archive, artifact_root(opts, target)) do
      resolve_exec(opts, target)
    end
  end

  defp resolve_exec(opts, target) do
    exec = cache_path(opts, target)
    if File.regular?(exec), do: {:ok, exec}, else: {:error, {:exec_missing, exec}}
  end

  defp expected_sha(checksums, target) do
    case Map.get(checksums, target) do
      sha when is_binary(sha) and byte_size(sha) > 0 -> {:ok, sha}
      _absent -> {:error, {:no_checksum_for_target, target}}
    end
  end

  defp verify(bytes, expected) do
    actual = :crypto.hash(:sha256, bytes) |> Base.encode16(case: :lower)

    if actual == String.downcase(expected),
      do: :ok,
      else: {:error, {:checksum_mismatch, expected: expected, actual: actual}}
  end

  # macOS ships a zipped, signed `.app`; extract with `ditto` so the code signature
  # (Contents/_CodeSignature/CodeResources + xattrs) survives — plain `:erl_tar`/`:zip`
  # strips it and the bundle then fails Gatekeeper/TCC. Verify the signature after, to
  # fail loud on a corrupt/tampered download (a second gate beyond the sha256).
  #
  # Extract into a STAGING sibling and only publish the verified bundle into `dest_dir`
  # atomically: a ditto or codesign-verify failure must never leave an unverified app
  # where `ensure_downloaded/1`'s `File.regular?` short-circuit would trust it on the
  # next resolve (bypassing both integrity gates).
  defp extract("macos-" <> _, archive, dest_dir) do
    staging = dest_dir <> ".staging"
    File.rm_rf!(staging)
    File.mkdir_p!(staging)
    zip = Path.join(staging, "download.zip")
    File.write!(zip, archive)
    app = Path.join(staging, @app_bundle)

    try do
      with :ok <- ditto_extract(zip, staging),
           :ok <- verify_signature(app) do
        publish_app(app, dest_dir)
      end
    after
      File.rm_rf(staging)
    end
  end

  # Linux ships a tarball of bare binaries — no signature to preserve, so `:erl_tar`
  # is fine. Both are found before either is written, and the helper is renamed
  # into place last: the cache is judged by the helper alone, so it must never
  # stand without its badge beside it.
  defp extract(_target, archive, dest_dir) do
    with {:ok, entries} <- untar(archive),
         {:ok, badge} <- archive_entry(entries, @indicator),
         {:ok, helper} <- archive_entry(entries, @command) do
      File.mkdir_p!(dest_dir)
      write_executable(dest_dir, @indicator, badge)
      write_executable(dest_dir, @command, helper)
    end
  end

  defp untar(archive) do
    case :erl_tar.extract({:binary, archive}, [:memory, :compressed]) do
      {:ok, entries} -> {:ok, entries}
      {:error, reason} -> {:error, {:untar, reason}}
    end
  end

  defp archive_entry(entries, name) do
    case Enum.find(entries, fn {entry, _bin} -> Path.basename(to_string(entry)) == name end) do
      {_entry, binary} -> {:ok, binary}
      nil -> {:error, {:binary_not_in_archive, name}}
    end
  end

  # Written under another name beside its own, then renamed into place: a resolve
  # never sees half a binary, and the helper's arrival, the last write, is one
  # step. A failed write leaves no partial file behind.
  defp write_executable(dest_dir, name, binary) do
    exec = Path.join(dest_dir, name)
    partial = Path.join(dest_dir, ".#{name}.partial")

    try do
      File.write!(partial, binary)
      File.chmod!(partial, 0o755)
      File.rename!(partial, exec)
    rescue
      error ->
        File.rm(partial)
        reraise error, __STACKTRACE__
    end
  end

  defp ditto_extract(zip, dest_dir) do
    case System.cmd("ditto", ["-x", "-k", zip, dest_dir], stderr_to_stdout: true) do
      {_out, 0} -> :ok
      {out, code} -> {:error, {:ditto_failed, code, String.trim(out)}}
    end
  end

  defp verify_signature(app) do
    case System.cmd("codesign", ["--verify", "--deep", "--strict", app], stderr_to_stdout: true) do
      {_out, 0} -> :ok
      {out, code} -> {:error, {:codesign_verify_failed, code, String.trim(out)}}
    end
  end

  # Atomically move the VERIFIED bundle from staging into the cache dir (same
  # filesystem → a rename, so a resolve never sees a half-written bundle).
  #
  # Replacing an EXISTING installed bundle deletes a registered, signed .app —
  # the operation macOS App Management (kTCCServiceSystemPolicyAppBundles)
  # guards. If the embedding process lacks that grant the delete/rename comes
  # back :eperm/:eacces; surface it as a typed error naming the gate instead of
  # raising a bare File.Error that reads like a disk fault.
  defp publish_app(app, dest_dir) do
    File.mkdir_p!(dest_dir)
    final = Path.join(dest_dir, @app_bundle)

    case replace_bundle(app, final) do
      :ok ->
        :ok

      {:error, posix} when posix in [:eperm, :eacces] ->
        {:error, {:app_management_denied, final, posix}}

      {:error, reason} ->
        {:error, {:publish_failed, final, reason}}
    end
  end

  # The same delete `prune/1` uses, so a refusal inside the old bundle comes back as
  # the refusal itself, never as its top folder left not empty.
  defp replace_bundle(app, final) do
    with :ok <- remove_existing(final), do: File.rename(app, final)
  end

  defp remove_existing(path) do
    case remove_tree(path, 0) do
      :ok -> :ok
      {:error, reason, _file} -> {:error, reason}
    end
  end

  # The installed executable: inside the `.app` on macOS, a bare binary elsewhere.
  defp cache_path(opts, target) do
    Path.join([artifact_root(opts, target), exec_relpath(target)])
  end

  # Directory a target's artifact extracts into (`<cache>/<version>/<target>/`).
  defp artifact_root(opts, target) do
    root = Keyword.get(opts, :cache_dir, default_cache_dir())
    Path.join([root, version(), target])
  end

  defp exec_relpath("macos-" <> _), do: Path.join([@app_bundle, "Contents", "MacOS", @command])
  defp exec_relpath(_), do: @command

  defp default_cache_dir, do: :filename.basedir(:user_cache, "compux")

  @doc """
  Release artifact filename for a target: a zipped signed `.app` on macOS (its code
  signature must survive extraction), a tarball of bare binaries elsewhere. Public so the
  `compux.checksum` task names artifacts identically.
  """
  @spec artifact_name(String.t(), String.t()) :: String.t()
  def artifact_name(version, target),
    do: "#{@command}-#{version}-#{target}.#{archive_ext(target)}"

  defp archive_ext("macos-" <> _), do: "zip"
  defp archive_ext(_), do: "tar.gz"

  defp artifact_url(target) do
    version = version()
    "#{@release_base}/v#{version}/#{artifact_name(version, target)}"
  end

  # The loaded app version, resolved at runtime so it is correct no matter which
  # project embeds compux (a compile-time `Mix.Project.config()` is not).
  defp version, do: to_string(Application.spec(:compux, :vsn))

  defp default_fetch(url) do
    {:ok, _} = Application.ensure_all_started(:inets)
    {:ok, _} = Application.ensure_all_started(:ssl)

    # customize_hostname_check is required for wildcard certs: GitHub serves
    # release assets from release-assets.githubusercontent.com behind a
    # *.githubusercontent.com cert, and Erlang's default DNS-ID matching
    # rejects wildcards unless the HTTPS match function is supplied.
    http_opts = [
      ssl: [
        verify: :verify_peer,
        cacerts: :public_key.cacerts_get(),
        customize_hostname_check: [
          match_fun: :public_key.pkix_verify_hostname_match_fun(:https)
        ]
      ],
      autoredirect: true,
      connect_timeout: @connect_timeout_ms,
      timeout: @download_timeout_ms
    ]

    request = {String.to_charlist(url), []}

    case :httpc.request(:get, request, http_opts, body_format: :binary) do
      {:ok, {{_version, 200, _reason}, _headers, body}} -> {:ok, body}
      {:ok, {{_version, status, _reason}, _headers, _body}} -> {:error, {:http_status, status}}
      {:error, reason} -> {:error, {:http_error, reason}}
    end
  end

  defp host_os do
    case :os.type() do
      {:unix, :darwin} -> {:ok, "macos"}
      {:unix, :linux} -> {:ok, "linux"}
      other -> {:error, {:unsupported_os, other}}
    end
  end

  defp host_arch do
    arch = List.to_string(:erlang.system_info(:system_architecture))

    cond do
      String.contains?(arch, "aarch64") or String.contains?(arch, "arm64") -> {:ok, "aarch64"}
      String.contains?(arch, "x86_64") or String.contains?(arch, "amd64") -> {:ok, "x86_64"}
      true -> {:error, {:unsupported_arch, arch}}
    end
  end
end
