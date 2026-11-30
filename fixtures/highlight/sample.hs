{-# LANGUAGE LambdaCase #-}
module Main where

import qualified Data.Map as M

-- | A binary tree.
data Tree a = Leaf | Node (Tree a) a (Tree a)
  deriving (Show, Eq)

insert :: Ord a => a -> Tree a -> Tree a
insert x = \case
  Leaf -> Node Leaf x Leaf
  t@(Node l y r)
    | x < y     -> Node (insert x l) y r
    | otherwise -> t

main :: IO ()
main = print (insert (3 :: Int) Leaf) >> putStrLn "done"
