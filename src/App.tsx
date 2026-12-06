import { useEffect, useState } from "react";
import { api, type Person } from "./lib/api";
import { Library } from "./Library";
import { Friends } from "./Friends";
import { Reader } from "./reader/Reader";

export default function App() {
  const [openBook, setOpenBook] = useState<string | null>(null);
  const [showFriends, setShowFriends] = useState(false);
  // The local reader, shared so a rename shows up everywhere at once.
  const [me, setMe] = useState<Person | null>(null);
  useEffect(() => {
    api.getMe().then(setMe).catch(console.error);
  }, []);

  if (openBook && me) return <Reader key={openBook} bookId={openBook} me={me} onBack={() => setOpenBook(null)} />;
  if (showFriends) return <Friends onBack={() => setShowFriends(false)} />;
  return <Library me={me} onMeChange={setMe} onOpen={setOpenBook} onFriends={() => setShowFriends(true)} />;
}
