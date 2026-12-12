-- PLAN_egison.md E0/E5: the Sweet Egison comparator.
--
-- This is the reference half of the E5 differential: the same frozen
-- workloads as `docs/data/egison/benchmark_manifest.json`, expressed with
-- sweet-egison 0.1.2.1's matchers and `dfs`/`bfs`, folded with the manifest's
-- order-sensitive checksum. `scripts/egison-compare` runs it, compares each
-- checksum and row count with the manifest, and reports the Austral/Sweet
-- ratio. The workload list is compiled in rather than read from the manifest:
-- a comparator that parses the thing it is checked against cannot disagree with
-- it.
--
-- Timing shape: every workload rebuilds its input inside the timed region,
-- because the Austral side's `call` takes no arguments and rebuilds its
-- `Target` per call. One warm-up run is discarded, then `--iterations` are
-- sampled; the printed `min_us`/`median_us` are wall-clock microseconds, since
-- most of these workloads finish inside a millisecond.
--
-- With `--iterations 1` there is no warm-up: the single sample is the first
-- evaluation, which is what `scripts/egison-compare` uses so that a sample
-- cannot be served from the constant the previous one built. In-process
-- repetition measures the fold, not the workload, because GHC floats the
-- input-building expression into a shared constant.
--
-- Two deliberate representation choices, both reported by
-- `scripts/egison-compare`:
--
--   * `set_repeat_400` passes the Set matcher the 200 distinct values. Sweet's
--     `Set` treats equal values at different positions as distinct (measured:
--     `[1,1,2]` yields nine pairs), while the Austral rule's construction folds
--     duplicates before matching; the manifest's model is over the distinct
--     values, so that is the input supplied here.
--   * the prime fair-search rows enumerate the prime list rather than testing
--     each odd-series cell for primality. The matched set and its BFS order are
--     the same (verified by checksum), but the number of candidates tested is
--     not; the comparator never claims an equal internal work count. The
--     `set_stream_*` rows match the unbounded series directly, because a set's
--     two independent choices are what the BFS diagonal is for.
--
-- SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE QuasiQuotes #-}

module Main (main) where

import Control.Egison
import Control.Monad (when)
import Data.List (nub, sort)
import Data.Maybe (listToMaybe)
import Data.Set qualified as Set
import System.Environment (getArgs)
import System.Exit (exitFailure)
import System.IO (hFlush, hPutStrLn, stderr, stdout)
import Text.Printf (printf)
import Data.Time.Clock (diffUTCTime, getCurrentTime)

modulus :: Int
modulus = 1000000007

-- The manifest's row fold: `h = (h*131 + left*31 + right) mod 1e9+7`.
foldRows :: [(Int, Int)] -> Int
foldRows = foldl' step 0
  where
    step !h (l, r) = (h * 131 + l * 31 + r) `mod` modulus

-- The Fock runners' event fold: `h = (h*131 + value) mod 1e9+7`.
foldEvents :: [Int] -> Int
foldEvents = foldl' (\ !h v -> (h * 131 + v) `mod` modulus) 0

type Workload = (String, Int -> (Int, Int))

-- | One workload: its id and a run returning (checksum, matched rows).
workloads :: [Workload]
workloads =
  [ ("comb2_1600", \_ -> runComb2 1600)
  , ("comb2_3200", \_ -> runComb2 3200)
  , ("first_hit_start", \_ -> runFirstSum 3200 1)
  , ("first_hit_end", \_ -> runFirstSum 3200 6397)
  , ("no_hit", \_ -> runFirstSum 3200 (-5))
  , ("unordered_raw_200", \_ -> runRaw 200 100)
  , ("unordered_raw_400", \_ -> runRaw 400 200)
  , ("unordered_dedup_200", \_ -> runDedup 200 100)
  , ("unordered_dedup_400", \_ -> runDedup 400 200)
  , ("perm2_200", \_ -> runPerm2 [0 .. 199])
  , ("perm2_400", \_ -> runPerm2 [0 .. 399])
  , ("perm2_duplicate", \_ -> runPerm2 [1, 1, 2, 3, 3])
  , ("set_pairs_100", \_ -> runSet [0 .. 99])
  , ("set_pairs_200", \_ -> runSet [0 .. 199])
  , ("set_repeat_400", \_ -> runSet (nub [i `mod` 200 | i <- [0 .. 399]]))
  , ("twin_first", \_ -> runTwin 1)
  , ("twin_prefix_50", \_ -> runTwin 50)
  , ("sexy_first", \_ -> runSexy 1)
  , ("sexy_prefix_50", \_ -> runSexy 50)
  , ("sexy_prefix_128", \_ -> runSexy 128)
  , ("set_stream_first", \_ -> runSetStream 1)
  , ("set_stream_prefix_50", \_ -> runSetStream 50)
  , ("fock_normal_order", \_ -> runNormalOrder [2, 3, 4, 5, 6, 7, 8, 9])
  , ("fock_first_violation", \_ -> runFirstViolation [2, 3, 4, 5, 6, 7])
  , ("fock_wick", \_ -> runWick [2, 3, 4, 5, 6, 7])
  ]

-- ---- list family -----------------------------------------------------------

-- | Every `i < j` position pair over `[0..n-1]`, in the rule's DFS order.
runComb2 :: Int -> (Int, Int)
runComb2 n =
  let pairs = matchAll dfs [0 .. n - 1] (List Eql)
        [[mc| _ ++ $x : _ ++ $y : _ -> (x, y) |]]
  in (foldRows pairs, n * (n - 1) `div` 2)

-- | The first `i < j` pair whose values sum to the goal, as the rule's row.
runFirstSum :: Int -> Int -> (Int, Int)
runFirstSum n goal =
  let hits = matchAll dfs [0 .. n - 1] (List Eql)
        [[mc| _ ++ $x : _ ++ $y : _ -> (x, y) |]]
      found = listToMaybe [ (x, y) | (x, y) <- hits, x + y == goal ]
  in case found of
       Just (x, y) -> (x * 31 + y, 1)
       Nothing -> (-1, 0)

-- | Every `i < j` row over `[i mod m]`, unfiltered.
runRaw :: Int -> Int -> (Int, Int)
runRaw n m =
  let values = [i `mod` m | i <- [0 .. n - 1]]
      pairs = matchAll dfs values (List Eql)
        [[mc| _ ++ $x : _ ++ $y : _ -> (x, y) |]]
  in (foldRows pairs, n * (n - 1) `div` 2)

-- | The caller-side `nub`: first occurrence of each unordered pair survives.
runDedup :: Int -> Int -> (Int, Int)
runDedup n m =
  let values = [i `mod` m | i <- [0 .. n - 1]]
      pairs = matchAll dfs values (List Eql)
        [[mc| _ ++ $x : _ ++ $y : _ -> (x, y) |]]
      -- values are in [0..m-1], so the unordered pair is already its sorted form
      (total, seen) = foldl' step (0 :: Int, Set.empty :: Set.Set (Int, Int)) pairs
      step (!h, !s) (x, y) =
        let p@(lo, hi) = (min x y, max x y)
        in if p `Set.member` s then (h, s) else ((h * 131 + lo * 31 + hi) `mod` modulus, Set.insert p s)
  in (total, Set.size seen)

-- ---- multiset family -------------------------------------------------------

-- | Every ordered pair of distinct positions, in the multiset matcher's order.
runPerm2 :: [Int] -> (Int, Int)
runPerm2 values =
  let pairs = matchAll dfs values (Multiset Eql)
        [[mc| $x : $y : _ -> (x, y) |]]
  in (foldRows pairs, length values * (length values - 1))

-- ---- set family ------------------------------------------------------------

-- | Every ordered pair of values, repeats allowed, on distinct values.
runSet :: [Int] -> (Int, Int)
runSet values =
  let pairs = matchAll dfs values (Set Eql)
        [[mc| $x : $y : _ -> (x, y) |]]
  in (foldRows pairs, length values * length values)

-- | The first `n` rows of the two-infinite-choice set search: both binders
-- select from the unbounded series, matched with the library's BFS.
runSetStream :: Int -> (Int, Int)
runSetStream n =
  let pairs = take n $ matchAll bfs [0 ..] (Set Eql)
        [[mc| $x : $y : _ -> (x, y) |]]
  in (foldRows pairs, length pairs)

-- ---- fair search -----------------------------------------------------------

primes :: [Int]
primes = sieve [2 ..]
  where
    sieve (p : xs) = p : sieve [x | x <- xs, x `mod` p /= 0]
    sieve [] = []

-- | First `n` twin-prime pairs over the prime list, with the library's BFS.
runTwin :: Int -> (Int, Int)
runTwin n =
  let pairs = take n $ matchAll bfs primes (List Eql)
        [[mc| _ ++ $p : #(p + 2) : _ -> (p, p + 2) |]]
  in (foldRows pairs, length pairs)

-- | First `n` `(p, p+6)` pairs over the prime list, with the library's BFS.
runSexy :: Int -> (Int, Int)
runSexy n =
  let pairs = take n $ matchAll bfs primes (List Eql)
        [[mc| _ ++ $p : _ ++ #(p + 6) : _ -> (p, p + 6) |]]
  in (foldRows pairs, length pairs)

-- ---- Fock family -----------------------------------------------------------

-- Codes: even = Annihilate, odd = Create; the mode is the code's half.
isAnnihilate :: Int -> Bool
isAnnihilate code = code `mod` 2 == 0

modeOf :: Int -> Int
modeOf code = code `div` 2

-- | B9b's `normalOrder'`, as the event stream the runners fold.
runNormalOrder :: [Int] -> (Int, Int)
runNormalOrder codes =
  let (events, terms) = normalOrderEvents ([], 0) codes
  in (foldEvents events, terms)

normalOrderEvents :: ([Int], Int) -> [Int] -> ([Int], Int)
normalOrderEvents (events, terms) ops =
  case findFirstViolation ops of
    Nothing -> (events ++ [1] ++ ops ++ [100], terms + 1)
    Just (position, m1, m2) ->
      let (events1, terms1) =
            if m1 == m2
              then normalOrderEvents (events, terms) (removeAt position (removeAt (position + 1) ops))
              else (events, terms)
          swapped = take position ops ++ [ops !! (position + 1), ops !! position] ++ drop (position + 2) ops
      in normalOrderEvents (events1, terms1) swapped

-- | B9b's `findFirstViolation`: the first adjacent Annihilate/Create pair.
-- The parity is filtered here rather than named in the pattern: `$m1` is an
-- Int, and a value pattern would need a constructor, not a code.
findFirstViolation :: [Int] -> Maybe (Int, Int, Int)
findFirstViolation ops =
  let indexed = zip [0 ..] ops
      adjacent = matchAll dfs indexed (List (Something, Eql))
        [[mc| _ ++ ($i, $m1) : (_, $m2) : _ -> (i, m1, m2) |]]
  in listToMaybe
       [ (i, modeOf m1, modeOf m2)
       | (i, m1, m2) <- adjacent
       , isAnnihilate m1
       , not (isAnnihilate m2)
       ]

removeAt :: Int -> [a] -> [a]
removeAt i xs = take i xs ++ drop (i + 1) xs

-- | The first violation of the string, as the runner's one row.
runFirstViolation :: [Int] -> (Int, Int)
runFirstViolation codes =
  case findFirstViolation codes of
    Just (i, m1, m2) -> (i * 100 + m1 * 10 + m2, 1)
    Nothing -> (-1, 0)

-- | B9b's `wickContractions`: every ordered (Annihilate, Create) pair.
runWick :: [Int] -> (Int, Int)
runWick codes =
  let indexed = zip [0 ..] codes
      pairs = filter wanted $ matchAll dfs indexed (Multiset (Something, Eql))
        [[mc| ($i, $m1) : ($j, $m2) : _ -> (i, j, m1, m2) |]]
      wanted (_, _, m1, m2) = isAnnihilate m1 && not (isAnnihilate m2)
      events = concatMap emit pairs
      emit (i, j, m1, m2) =
        let lo = min i j
            hi = max i j
            remaining = removeAt lo (removeAt hi codes)
            delta = if modeOf m1 == modeOf m2 then 1 else 0
        in [i, j, delta] ++ remaining ++ [100]
  in (foldEvents events, length pairs)

-- ---- driver ----------------------------------------------------------------

-- | Microseconds for one run, forcing the checksum and the row count.
timed :: Workload -> IO Integer
timed (_, action) = do
  start <- getCurrentTime
  let (checksum, rows) = action 0
  checksum `seq` rows `seq` return ()
  end <- getCurrentTime
  let seconds = realToFrac (diffUTCTime end start) :: Double
  return (max 0 (round (seconds * 1000000)))

median :: [Integer] -> Integer
median [] = 0
median xs = sort xs !! (length xs `div` 2)

main :: IO ()
main = do
  args <- getArgs
  let iterations = parseIterations args
      only = parseOnly args
      selected = filter (\(name, _) -> maybe True (== name) only) workloads
  when (only /= Nothing && null selected) $ do
    hPutStrLn stderr "unknown workload"
    exitFailure
  printf "# ghc 9.10.3, sweet-egison 0.1.2.1, flags -O2, iterations %d\n" iterations
  printf "# id\tchecksum\trows\tmin_us\tmedian_us\n"
  printf "# note: fair-search rows enumerate primes; the Austral side scans the odd series for primality\n"
  mapM_ (report iterations) selected

report :: Int -> Workload -> IO ()
report iterations workload@(name, _) = do
  when (iterations > 1) $
    timed workload >> return () -- warm-up, discarded
  samples <- mapM (const (timed workload)) [1 .. iterations]
  let (checksum, rows) = snd workload 0
  checksum `seq` rows `seq` return ()
  printf "%s\t%d\t%d\t%d\t%d\n" name checksum rows (minimum samples) (median samples)
  hFlush stdout

-- | The value after the first `flag` in the argument list, wherever it sits.
flagValue :: String -> [String] -> Maybe String
flagValue flag (arg : val : rest)
  | arg == flag = Just val
  | otherwise = flagValue flag (val : rest)
flagValue _ _ = Nothing

parseIterations :: [String] -> Int
parseIterations args = maybe 3 read (flagValue "--iterations" args)

parseOnly :: [String] -> Maybe String
parseOnly args = flagValue "--only" args
